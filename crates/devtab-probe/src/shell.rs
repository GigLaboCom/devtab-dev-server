//! The console: one connection, greeted once; a line is a method and its params as JSON, and every frame is
//! printed as it comes. The history of lines stays in memory; nothing is written to disk.

use crate::port::{Hello, Next, Port};
use crate::target::Target;
use devtab_companion_api::envelope::ServerFrame;
use serde_json::{Value, json};
use std::io::{BufRead as _, Write as _};
use std::sync::mpsc;
use std::time::Duration;

const HELP: &str = "\
  <method> [{json}]   call a method (params default to {})
  cancel <id>         cancel a running call
  events              show or hide events (shown by default)
  welcome             the welcome of this connection again
  history             the lines typed so far
  help                this text
  quit                close the connection and stop";

/// Runs the console until `quit` or the end of input.
pub fn run(target: &Target, timeout: Duration) -> Result<(), String> {
    let mut port = target
        .open_port()
        .map_err(|e| format!("cannot start the relay: {e}"))?;
    let welcome = match port.hello("probe", &[devtab_companion_api::API_VERSION], None, timeout) {
        Hello::Welcome(w) => *w,
        other => return Err(format!("no welcome: {other:?}")),
    };
    println!(
        "connected: companion {}, server {}, {} methods. `help` for commands.",
        welcome.companion,
        welcome.server,
        welcome.methods.len()
    );
    let (tx, rx) = mpsc::channel::<Option<String>>();
    std::thread::Builder::new()
        .name("probe-stdin".into())
        .spawn(move || {
            let stdin = std::io::stdin();
            for line in stdin.lock().lines() {
                let Ok(line) = line else { break };
                if tx.send(Some(line)).is_err() {
                    return;
                }
            }
            let _ = tx.send(None);
        })
        .map_err(|e| e.to_string())?;
    let mut history: Vec<String> = Vec::new();
    let mut show_events = true;
    prompt();
    loop {
        match port.next(Duration::from_millis(50)) {
            Next::Frame(r) => {
                let is_event = matches!(r.frame, ServerFrame::Event { .. });
                if !is_event || show_events {
                    let text = serde_json::to_string(&r.frame).unwrap_or_default();
                    let chunks = if r.chunks > 0 {
                        format!(" ({} chunks)", r.chunks)
                    } else {
                        String::new()
                    };
                    println!("\n← {} B{chunks}: {}", r.bytes, truncate(&text, 4000));
                    prompt();
                }
            }
            Next::Closed => {
                println!(
                    "\nthe connection closed{}",
                    port.last_error
                        .as_ref()
                        .map(|e| format!(": {}", e.code.as_str()))
                        .unwrap_or_default()
                );
                break;
            }
            Next::Bad(why) => println!("\n! {why}"),
            Next::Timeout => {}
        }
        match rx.try_recv() {
            Ok(Some(line)) => {
                let line = line.trim().to_owned();
                if line.is_empty() {
                    prompt();
                    continue;
                }
                history.push(line.clone());
                if !command(&line, &mut port, &mut show_events, &history, &welcome) {
                    break;
                }
                prompt();
            }
            Ok(None) | Err(mpsc::TryRecvError::Disconnected) => break,
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }
    port.close();
    Ok(())
}

fn prompt() {
    print!("probe> ");
    let _ = std::io::stdout().flush();
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        format!("{}…", s.chars().take(n).collect::<String>())
    } else {
        s.to_owned()
    }
}

/// One line; false to stop.
fn command(
    line: &str,
    port: &mut Port,
    show_events: &mut bool,
    history: &[String],
    welcome: &devtab_companion_api::envelope::Welcome,
) -> bool {
    let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    match word {
        "quit" | "exit" => return false,
        "help" => println!("{HELP}"),
        "events" => {
            *show_events = !*show_events;
            println!(
                "events are {}",
                if *show_events { "shown" } else { "hidden" }
            );
        }
        "history" => {
            for (i, h) in history.iter().enumerate() {
                println!("{:>3}  {h}", i + 1);
            }
        }
        "welcome" => println!(
            "{}",
            serde_json::to_string_pretty(welcome).unwrap_or_default()
        ),
        "cancel" => match rest.trim().parse::<u64>() {
            Ok(id) => match port.send_cancel(id) {
                Ok(()) => println!("→ cancel {id}"),
                Err(e) => println!("! {e}"),
            },
            Err(_) => println!("cancel <id>"),
        },
        method => {
            let params: Value = if rest.trim().is_empty() {
                json!({})
            } else {
                match serde_json::from_str(rest) {
                    Ok(v) => v,
                    Err(e) => {
                        println!("the params are not JSON: {e}");
                        return true;
                    }
                }
            };
            if !welcome.methods.iter().any(|m| m == method) {
                println!("(the companion does not list {method} in welcome; sent anyway)");
            }
            match port.send_call(method, params) {
                Ok(id) => println!("→ call #{id} {method}"),
                Err(e) => println!("! {e}"),
            }
        }
    }
    true
}
