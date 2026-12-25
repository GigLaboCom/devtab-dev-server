//! Linux: whether the system lets a Firefox from a Snap start the relay. That Firefox does not start a Native Messaging
//! host itself: the desktop's portal (`xdg-desktop-portal`, with Ubuntu's own part for browser extensions) starts it,
//! asks the person first and keeps the answer in its permission store. A refusal, or on Ubuntu 24.04 no answer within
//! 25 seconds, is kept as `no`, and nothing is asked again. `devtab doctor` reads the answer and says how to be asked
//! again; nothing here changes it: it is the person's.

use devtab_companion_api::NATIVE_HOST_NAME;

const STORE: &str = "org.freedesktop.impl.portal.PermissionStore";
const STORE_PATH: &str = "/org/freedesktop/impl/portal/PermissionStore";
/// The portal's table of the browsers' hosts, and the Snap as the portal names it.
const TABLE: &str = "webextensions";
const SNAP: &str = "snap.firefox";

/// The command that forgets the kept answer, so that the system asks again.
pub fn ask_again_command() -> String {
    format!(
        "busctl --user call {STORE} {STORE_PATH} {STORE} DeletePermission sss {TABLE} {NATIVE_HOST_NAME} {SNAP}"
    )
}

/// Whether the kept answer is `no`. False too when there is none, or it cannot be asked (`busctl`, systemd's own
/// client, for at most two seconds).
pub fn refused() -> bool {
    std::process::Command::new("busctl")
        .args(["--user", "--timeout=2", "--json=short", "call"])
        .args([STORE, STORE_PATH, STORE, "Lookup", "ss"])
        .args([TABLE, NATIVE_HOST_NAME])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success() && says_no(&o.stdout))
}

/// `Lookup`'s answer: the permissions of each application, then the entry's data.
fn says_no(answer: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(answer)
        .is_ok_and(|answer| answer["data"][0][SNAP][0] == "no")
}

#[cfg(test)]
mod tests {
    use super::says_no;

    #[test]
    fn only_a_kept_no_of_the_snap_is_a_refusal() {
        let answer = |of: &str| {
            says_no(
                format!(r#"{{"type":"a{{sas}}v","data":[{of},{{"type":"y","data":0}}]}}"#)
                    .as_bytes(),
            )
        };
        assert!(answer(r#"{"snap.firefox":["no"]}"#));
        assert!(answer(r#"{"snap.chromium":["yes"],"snap.firefox":["no"]}"#));
        for other in [
            "{}",
            r#"{"snap.firefox":["yes"]}"#,
            r#"{"snap.firefox":["ask"]}"#,
            r#"{"snap.firefox":[]}"#,
            r#"{"snap.chromium":["no"]}"#,
        ] {
            assert!(!answer(other), "{other}");
        }
        assert!(!says_no(b""));
        assert!(!says_no(b"b false\n"));
    }
}
