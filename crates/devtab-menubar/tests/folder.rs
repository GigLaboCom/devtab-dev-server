//! The connection on which the supervisor asks for the window to choose a folder (`folder-window`), against a stand-in
//! of the supervisor on a socket in a temporary home: an older one, which refuses the request, one that asks, one that
//! goes away with the window open. And "Add Project…" of the menu, which sends what `devtab add` sends. No window is
//! shown. One test, in a process of its own: reaching the socket changes the process's current folder.

#![allow(clippy::unwrap_used, clippy::too_many_lines)] // test code

use devtab_companion_api::admin::AdminResponse;
use devtab_companion_api::folder_window::FolderAnswer;
use devtab_companion_api::frames::{read_frame, write_frame};
use devtab_companion_api::layout::{ADMIN_SOCKET, Layout};
use devtab_companion_api::platform::net::{UnixListener, UnixStream};
use devtab_menubar::folder::{Again, add, turn};
use devtab_menubar::worker::{POLL, Shared, lock};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

const MAX: usize = 1 << 20;

fn read(stream: &mut UnixStream) -> Value {
    serde_json::from_slice(&read_frame(stream, MAX).unwrap().unwrap()).unwrap()
}

fn write(stream: &mut UnixStream, value: &Value) {
    write_frame(stream, &serde_json::to_vec(value).unwrap(), MAX).unwrap();
}

/// A supervisor for one connection: takes the request, answers it, and goes on with `then`. What was asked.
fn supervisor(
    layout: &Layout,
    answer: AdminResponse,
    then: impl FnOnce(UnixStream) + Send + 'static,
) -> std::thread::JoinHandle<Value> {
    let _ = std::fs::remove_file(layout.admin_socket());
    // By its name inside its folder, as the supervisor binds it: the full path is longer than a socket's.
    std::env::set_current_dir(layout.run()).unwrap();
    let listener = UnixListener::bind(ADMIN_SOCKET).unwrap();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let request = read(&mut stream);
        write(&mut stream, &serde_json::to_value(&answer).unwrap());
        then(stream);
        request
    })
}

fn notices(shared: &Mutex<Shared>) -> Vec<String> {
    std::mem::take(&mut lock(shared).notices)
        .into_iter()
        .map(|n| n.body)
        .collect()
}

#[test]
fn the_supervisor_asks_for_the_window_and_the_menu_sends_what_devtab_add_sends() {
    let home = std::env::temp_dir().join(format!("dtmb-folder-window-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let layout = Layout::for_home(&home);
    std::fs::create_dir_all(layout.run()).unwrap();
    let shared = Mutex::new(Shared::default());
    let ok = || AdminResponse::Ok { result: json!({}) };
    let never = |_: Option<String>| -> FolderAnswer { panic!("no window was asked for") };

    // No companion: soon again, and nothing to say to anybody.
    assert_eq!(turn(&layout, &shared, &never), Again::In(POLL));

    // An older companion does not know the request: seldom again, and no word of it either.
    let older = supervisor(
        &layout,
        AdminResponse::Error {
            code: "invalid-params".into(),
            message: "not a request of this companion".into(),
        },
        drop,
    );
    assert_eq!(
        turn(&layout, &shared, &never),
        Again::In(Duration::from_secs(60))
    );
    assert_eq!(older.join().unwrap(), json!({"command": "folder-window"}));

    // One that asks: the window is shown for the profile it names, and the answers go back in order.
    let asks = supervisor(&layout, ok(), |mut stream| {
        write(&mut stream, &json!({"profile": "Work"}));
        assert_eq!(
            read(&mut stream),
            json!({"outcome": "chosen", "path": "/w/app"})
        );
        // What a later companion may add is passed over.
        write(&mut stream, &json!({"later": true}));
        assert_eq!(read(&mut stream), json!({"outcome": "cancelled"}));
    });
    let shown = std::cell::RefCell::new(Vec::new());
    let again = turn(&layout, &shared, &|profile| {
        shown.borrow_mut().push(profile);
        if shown.borrow().len() == 1 {
            FolderAnswer::Chosen {
                path: "/w/app".into(),
            }
        } else {
            FolderAnswer::Cancelled
        }
    });
    asks.join().unwrap();
    assert_eq!(
        again,
        Again::In(POLL),
        "the companion ended: looked for again"
    );
    assert_eq!(*shown.borrow(), [Some("Work".to_owned()), None]);
    assert_eq!(notices(&shared), Vec::<String>::new());

    // The companion ends while the window is open: the folder chosen is not lost without a word.
    let (open_tx, open) = std::sync::mpsc::channel();
    let (gone_tx, gone) = std::sync::mpsc::channel();
    let leaves = supervisor(&layout, ok(), move |mut stream| {
        write(&mut stream, &json!({}));
        open.recv().unwrap();
        drop(stream);
        gone_tx.send(()).unwrap();
    });
    turn(&layout, &shared, &|_| {
        open_tx.send(()).unwrap();
        gone.recv().unwrap();
        FolderAnswer::Chosen {
            path: "/w/secret-project".into(),
        }
    });
    leaves.join().unwrap();
    // On Windows the first write after the other end closed may still be taken.
    if cfg!(unix) {
        let said = notices(&shared);
        assert_eq!(said.len(), 1);
        assert!(said[0].contains("The folder was not added"), "{said:?}");
        assert!(!said[0].contains("secret-project"), "{said:?}");
    }
    let _ = notices(&shared);

    // A system that shows no window: told, and never offered again.
    let asks = supervisor(&layout, ok(), |mut stream| {
        write(&mut stream, &json!({}));
        assert_eq!(read(&mut stream), json!({"outcome": "no-window"}));
    });
    let again = turn(&layout, &shared, &|_| FolderAnswer::NoWindow);
    asks.join().unwrap();
    assert_eq!(again, Again::Never);

    // "Add Project…" of the menu.
    let folder = Path::new("/w/secret-project");
    let added = AdminResponse::Ok {
        result: json!({
            "id": "p_aaaaaaaaaa", "class": "view", "via": "terminal", "new": true,
            "displayPath": "~/secret-project", "location": null, "changed": true,
            "profiles": ["Work"], "joined": ["Work"]
        }),
    };
    let asked = supervisor(&layout, added, drop);
    add(&layout, &shared, folder, Some("b_aaaaaaaaaa".into()));
    assert_eq!(
        asked.join().unwrap(),
        json!({
            "command": "add", "path": "/w/secret-project", "write": false, "tty": false,
            "profiles": ["b_aaaaaaaaaa"]
        })
    );
    assert_eq!(
        notices(&shared),
        ["The project was added to the browser profile Work."]
    );
    // Without a profile the request is the one an older companion knows; its refusal is told, without the folder.
    let asked = supervisor(
        &layout,
        AdminResponse::Error {
            code: "refused".into(),
            message: "not a git repository (no .git in the folder)".into(),
        },
        drop,
    );
    add(&layout, &shared, folder, None);
    assert!(asked.join().unwrap().get("profiles").is_none());
    assert_eq!(
        notices(&shared),
        ["The folder was not added: not a git repository (no .git in the folder)."]
    );
    std::fs::remove_file(layout.admin_socket()).unwrap();
    add(&layout, &shared, folder, None);
    assert!(notices(&shared)[0].contains("`devtab start`"));

    // Out of the folder first: Windows removes no folder that is a process's current one.
    std::env::set_current_dir(std::env::temp_dir()).unwrap();
    let _ = std::fs::remove_dir_all(&home);
}
