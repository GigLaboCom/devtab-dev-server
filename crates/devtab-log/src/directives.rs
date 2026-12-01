//! The filter: directives as in `RUST_LOG` (`tracing_subscriber::EnvFilter`), comma-separated — a bare level for
//! everything else, then `target=level`. A target matches every target it starts: `devtabd` takes `devtabd::git`
//! too, `ide` takes every crate of the server (`ide_host`, `ide_lsp`, …), and `devtab` would take both `devtabd` and
//! `devtab_host`.

use crate::record::Level;
use tracing_subscriber::EnvFilter;

/// The levels a directive may name.
pub const LEVELS: [&str; 6] = ["trace", "debug", "info", "warn", "error", "off"];

/// Builds the filter, or says what is wrong with the directives.
pub fn filter(directives: &str) -> Result<EnvFilter, String> {
    for part in parts(directives) {
        let level = part.rsplit_once('=').map_or(part, |(_, level)| level);
        if !LEVELS.contains(&level.to_ascii_lowercase().as_str()) {
            return Err(format!(
                "`{part}`: a directive is a level ({}) or target=level",
                LEVELS.join(", ")
            ));
        }
    }
    EnvFilter::builder()
        .with_regex(false)
        .parse(directives)
        .map_err(|e| format!("`{directives}`: {e}"))
}

/// Whether the directives make a filter.
pub fn check(directives: &str) -> Result<(), String> {
    filter(directives).map(drop)
}

fn parts(directives: &str) -> impl Iterator<Item = &str> {
    directives
        .split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
}

/// What a directive sets: its target, or `""` for the bare level.
fn key(directive: &str) -> &str {
    directive.rsplit_once('=').map_or("", |(target, _)| target)
}

/// What a directive gives a target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Named {
    Off,
    From(Level),
}

/// The level a directive that names `target` gives it — a directive for `target` itself or for a target it starts
/// with, the longest first, as the filter matches them; `None` when no directive names it (the bare level does not
/// count).
pub fn named_level(directives: &str, target: &str) -> Option<Named> {
    let (_, level) = parts(directives)
        .filter_map(|d| d.rsplit_once('='))
        .filter(|(t, _)| !t.is_empty() && !t.contains('[') && target.starts_with(t))
        .max_by_key(|(t, _)| t.len())?;
    let level = level.to_ascii_lowercase();
    if level == "off" {
        Some(Named::Off)
    } else {
        Some(Named::From(Level::parse(&level)?))
    }
}

/// `current` with each of `changes` put in: a directive for a target already there replaces it, a bare level
/// replaces the bare level (and comes first), anything else is added at the end.
pub fn merge(current: &str, changes: &[String]) -> String {
    let mut out: Vec<String> = parts(current).map(str::to_owned).collect();
    for change in changes.iter().flat_map(|c| parts(c)) {
        let k = key(change);
        if let Some(at) = out.iter().position(|d| key(d) == k) {
            change.clone_into(&mut out[at]);
        } else if k.is_empty() {
            out.insert(0, change.to_owned());
        } else {
            out.push(change.to_owned());
        }
    }
    out.join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directives_are_checked() {
        assert!(check("warn,devtabd=info").is_ok());
        assert!(check("debug").is_ok());
        assert!(check("devtabd::git=debug,ide=warn,browser=off").is_ok());
        assert!(check("").is_ok());
        assert!(check("devtabd=loud").is_err());
        assert!(check("devtabd").is_err());
        assert!(check("verbose").is_err());
    }

    #[test]
    fn a_change_replaces_its_target_and_the_bare_level_comes_first() {
        let base = "warn,devtabd=info";
        assert_eq!(merge(base, &["devtabd=debug".into()]), "warn,devtabd=debug");
        assert_eq!(
            merge(base, &["devtabd::git=debug".into()]),
            "warn,devtabd=info,devtabd::git=debug"
        );
        assert_eq!(merge(base, &["info".into()]), "info,devtabd=info");
        assert_eq!(
            merge("devtabd=info", &["error".into()]),
            "error,devtabd=info"
        );
        assert_eq!(
            merge(base, &["ide=debug,browser=off".into()]),
            "warn,devtabd=info,ide=debug,browser=off"
        );
    }

    #[test]
    fn the_level_a_directive_names_for_a_target() {
        assert_eq!(named_level("warn,devtabd=info", "browser"), None);
        assert_eq!(
            named_level("warn,browser=debug", "browser"),
            Some(Named::From(Level::Debug))
        );
        assert_eq!(named_level("browser=off", "browser"), Some(Named::Off));
        // The longest target that starts it wins; a longer target is another one.
        assert_eq!(
            named_level("b=error,browser=info,browser::x=debug", "browser"),
            Some(Named::From(Level::Info))
        );
        assert_eq!(
            named_level("brow=ERROR", "browser"),
            Some(Named::From(Level::Error))
        );
    }

    #[test]
    fn a_filter_takes_every_target_a_directive_starts() {
        use tracing::subscriber::with_default;
        use tracing_subscriber::layer::SubscriberExt as _;
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let layer = Recorder(seen.clone());
        let subscriber = tracing_subscriber::registry()
            .with(filter("warn,devtabd=info,devtabd::git=debug").unwrap())
            .with(layer);
        with_default(subscriber, || {
            tracing::info!(target: "devtabd::api", "a");
            tracing::debug!(target: "devtabd::api", "b");
            tracing::debug!(target: "devtabd::git::push", "c");
            tracing::info!(target: "ide_lsp", "d");
            tracing::warn!(target: "ide_lsp", "e");
        });
        assert_eq!(
            *seen.lock().unwrap(),
            ["devtabd::api", "devtabd::git::push", "ide_lsp"]
        );
    }

    struct Recorder(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

    impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Recorder {
        fn on_event(
            &self,
            event: &tracing::Event<'_>,
            _: tracing_subscriber::layer::Context<'_, S>,
        ) {
            self.0
                .lock()
                .unwrap()
                .push(event.metadata().target().to_owned());
        }
    }
}
