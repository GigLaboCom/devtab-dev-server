//! Whether a task of the Task Scheduler is the one this build defines (Windows): `devtab init` and `devtab menubar
//! on` register the companion's tasks again when their definition is another build's, and leave them alone when it
//! is this one's.
//!
//! The Task Scheduler gives its copy back (`schtasks /query /xml`) in a shape of its own: the elements in another
//! order, every element at its default left out (`<Enabled>true</Enabled>`, `<Priority>7</Priority>`), the account
//! of the principal as a SID, the registration's own facts added (its date, its author), the text in the console's
//! code page whatever the declaration says. So two definitions are compared by what they set, not by their text:
//! each trigger and each action by its kind, each element without children by its path and its text, an element at
//! its default as if it were absent, the accounts and the registration's facts left out.

/// An element: its path from the root (`Task/Triggers/TimeTrigger/Repetition/Interval`), and its text when it has
/// no child element.
type Element = (String, Option<String>);

/// What a definition sets, one entry each: a path and a text.
type Setting = (String, String);

/// The elements counted by their kind alone: a trigger (`LogonTrigger`, `TimeTrigger`) and an action (`Exec`), each
/// present whatever its children say — one whose children are all at their default still starts the task.
const KINDS_OF: &[&str] = &["Triggers", "Actions"];

/// What the comparison leaves out, by the end of the path: the account (the principal's is a SID in the Task
/// Scheduler's copy, the sign-in trigger's a name; both are whoever registered the task), and what the Task
/// Scheduler records about the registration itself.
const LEFT_OUT: &[&str] = &[
    "/UserId",
    "RegistrationInfo/Date",
    "RegistrationInfo/Author",
];

/// The defaults of the Task Scheduler's schema for the elements a definition may leave out, by the end of the
/// path: an element with this text sets nothing, and the Task Scheduler's copy leaves it out.
const DEFAULTS: &[(&str, &str)] = &[
    ("Settings/AllowStartOnDemand", "true"),
    ("Settings/MultipleInstancesPolicy", "IgnoreNew"),
    ("Settings/DisallowStartIfOnBatteries", "true"),
    ("Settings/StopIfGoingOnBatteries", "true"),
    ("Settings/AllowHardTerminate", "true"),
    ("Settings/StartWhenAvailable", "false"),
    ("Settings/RunOnlyIfNetworkAvailable", "false"),
    ("Settings/WakeToRun", "false"),
    ("Settings/Enabled", "true"),
    ("Settings/Hidden", "false"),
    ("Settings/RunOnlyIfIdle", "false"),
    ("Settings/ExecutionTimeLimit", "PT72H"),
    ("Settings/Priority", "7"),
    ("IdleSettings/Duration", "PT10M"),
    ("IdleSettings/WaitTimeout", "PT1H"),
    ("IdleSettings/StopOnIdleEnd", "true"),
    ("IdleSettings/RestartOnIdle", "false"),
    // Of every trigger: `LogonTrigger/Enabled`, `TimeTrigger/Enabled`.
    ("Trigger/Enabled", "true"),
    ("Repetition/StopAtDurationEnd", "false"),
    ("Principal/RunLevel", "LeastPrivilege"),
];

/// Whether the definition the Task Scheduler holds (`registered`, its `schtasks /query /xml`) sets what `wanted`
/// sets, no more and no less. Either text not understood counts as another definition.
pub fn same(registered: &str, wanted: &str) -> bool {
    matches!((settings(registered), settings(wanted)), (Some(a), Some(b)) if a == b)
}

/// What a definition sets: each trigger and action by its kind ([`KINDS_OF`]), and each element without children
/// but those [`LEFT_OUT`] and those at their default ([`DEFAULTS`]), with its text as [`comparable`] gives it; in an
/// order of its own (two triggers of one kind count twice).
fn settings(xml: &str) -> Option<Vec<Setting>> {
    let mut set: Vec<Setting> = Vec::new();
    for (path, text) in elements(xml)? {
        let parent = path.rsplit('/').nth(1).unwrap_or_default();
        if KINDS_OF.contains(&parent) {
            set.push((path, "(kind)".to_owned()));
            continue;
        }
        let Some(text) = text else {
            continue;
        };
        if LEFT_OUT.iter().any(|end| path.ends_with(end)) {
            continue;
        }
        let text = comparable(&text);
        if DEFAULTS
            .iter()
            .any(|(end, default)| path.ends_with(end) && text == comparable(default))
        {
            continue;
        }
        set.push((path, text));
    }
    set.sort();
    Some(set)
}

/// A text as two definitions are compared: without the spaces around it, in lower case (Windows compares paths
/// without case; the schema's words are written one way), and each run of characters outside ASCII as one `?`: the
/// Task Scheduler's copy comes in the console's code page, which turns them into other bytes or into `?` (a person's
/// name in the home folder's path).
fn comparable(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_run = false;
    for c in text.trim().chars() {
        if c.is_ascii() && c != '?' {
            out.push(c.to_ascii_lowercase());
            in_run = false;
        } else if !in_run {
            out.push('?');
            in_run = true;
        }
    }
    out
}

/// The elements of a definition, in the order they close, each with its text when it has no child element (the
/// entities replaced, the spaces around it kept). Not a reader of every XML: enough for a task's definition —
/// elements, attributes (not compared), text, comments, the declaration, the five named entities and numeric ones;
/// `None` for anything else (CDATA, a document type, an element left open, a closing tag that does not match).
fn elements(xml: &str) -> Option<Vec<Element>> {
    let mut out = Vec::new();
    // The open elements, and whether each has a child element yet.
    let mut open: Vec<(String, bool)> = Vec::new();
    let mut text = String::new();
    let mut rest = xml;
    while let Some(at) = rest.find('<') {
        text.push_str(&rest[..at]);
        rest = &rest[at..];
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = &after[after.find("-->")? + 3..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("<?") {
            rest = &after[after.find("?>")? + 2..];
            continue;
        }
        if rest.starts_with("<!") {
            return None;
        }
        let end = rest.find('>')?;
        let tag = &rest[1..end];
        rest = &rest[end + 1..];
        if let Some(closing) = tag.strip_prefix('/') {
            let (name, had_child) = open.pop()?;
            if local(closing.trim()) != name {
                return None;
            }
            let leaf = if had_child {
                None
            } else {
                Some(decode(&text)?)
            };
            out.push((path(&open, &name), leaf));
            text.clear();
            continue;
        }
        let empty = tag.ends_with('/');
        let name = local(tag.trim_end_matches('/').split_whitespace().next()?).to_owned();
        if let Some((_, had_child)) = open.last_mut() {
            *had_child = true;
        }
        // Between elements there is only the layout's white space.
        text.clear();
        if empty {
            out.push((path(&open, &name), Some(String::new())));
        } else {
            open.push((name, false));
        }
    }
    (open.is_empty() && rest.trim().is_empty()).then_some(out)
}

/// An element's name without its namespace's prefix.
fn local(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, local)| local)
}

/// The path of the element `name` inside the open elements.
fn path(open: &[(String, bool)], name: &str) -> String {
    open.iter()
        .map(|(n, _)| n.as_str())
        .chain(std::iter::once(name))
        .collect::<Vec<_>>()
        .join("/")
}

/// A text with its entities replaced: `&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`, `&#…;` and `&#x…;`; `None` for
/// another.
fn decode(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let end = rest[at..].find(';')? + at;
        let entity = &rest[at + 1..end];
        let c = match entity {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let code = if let Some(hex) = entity.strip_prefix("#x") {
                    u32::from_str_radix(hex, 16).ok()?
                } else {
                    entity.strip_prefix('#')?.parse().ok()?
                };
                char::from_u32(code)?
            }
        };
        out.push(c);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The companion's task as this build writes it, for the person `PC\person`.
    fn companion(template: &str) -> String {
        template
            .replace(
                "@DEVTABD@",
                r"C:\Users\a&amp;b\AppData\Local\DevTab.Dev\bin\devtabd.exe",
            )
            .replace("@STATE@", r"C:\Users\a&amp;b\AppData\Local\DevTab.Dev")
            .replace("@USER@", r"PC\person")
    }

    const COMPANION: &str =
        include_str!("../../../packaging/taskscheduler/dev.devtab.companion.xml.in");
    const MENU_BAR: &str =
        include_str!("../../../packaging/taskscheduler/dev.devtab.menubar.xml.in");

    /// What the Task Scheduler gave back for the companion's task of this build (Windows 10 22H2, `schtasks /query
    /// /xml` after `schtasks /create /xml`; its indentation left out here): the declaration that does not say the
    /// truth, the elements reordered, those at their default gone, the principal's account a SID, a line end of
    /// `\r\r\n`.
    const REGISTERED: &str = "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\r\n\
<Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\r\n\
  <RegistrationInfo>\r\n\
    <Description>DevTab.Dev companion (devtabd)</Description>\r\n\
    <URI>\\DevTab.Dev\\dev.devtab.companion</URI>\r\n\
  </RegistrationInfo>\r\n\
  <Principals>\r\n\
    <Principal id=\"Author\">\r\n\
      <UserId>S-1-5-21-1-2-3-1001</UserId>\r\n\
      <LogonType>InteractiveToken</LogonType>\r\n\
    </Principal>\r\n\
  </Principals>\r\n\
  <Settings>\r\n\
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\r\n\
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\r\n\
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>\r\n\
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\r\n\
    <RestartOnFailure>\r\n\
      <Count>3</Count>\r\n\
      <Interval>PT1M</Interval>\r\n\
    </RestartOnFailure>\r\n\
    <IdleSettings>\r\n\
      <StopOnIdleEnd>false</StopOnIdleEnd>\r\n\
      <RestartOnIdle>false</RestartOnIdle>\r\n\
    </IdleSettings>\r\n\
  </Settings>\r\n\
  <Triggers>\r\n\
    <LogonTrigger>\r\n\
      <UserId>PC\\person</UserId>\r\n\
    </LogonTrigger>\r\n\
    <TimeTrigger>\r\n\
      <StartBoundary>2026-01-01T00:00:00</StartBoundary>\r\n\
      <Repetition>\r\n\
        <Interval>PT1M</Interval>\r\n\
      </Repetition>\r\n\
    </TimeTrigger>\r\n\
  </Triggers>\r\n\
  <Actions Context=\"Author\">\r\n\
    <Exec>\r\n\
      <Command>C:\\Users\\a&amp;b\\AppData\\Local\\DevTab.Dev\\bin\\devtabd.exe</Command>\r\n\
      <WorkingDirectory>C:\\Users\\a&amp;b\\AppData\\Local\\DevTab.Dev</WorkingDirectory>\r\n\
    </Exec>\r\n\
  </Actions>\r\n\
</Task>";

    #[test]
    fn the_task_scheduler_s_copy_of_a_definition_is_the_same_definition() {
        let wanted = companion(COMPANION);
        assert!(same(REGISTERED, &wanted));
        // Read twice, the same; the definition is the same as itself.
        assert!(same(&wanted, &wanted));
        // Another account (another person registered it, or the same one under another name) is no difference.
        assert!(same(
            &REGISTERED.replace("S-1-5-21-1-2-3-1001", "S-1-5-21-9-9-9-1002"),
            &wanted
        ));
        // Nor the registration's date and author, which the Task Scheduler adds when a task is made otherwise.
        assert!(same(
            &REGISTERED.replace(
                "<RegistrationInfo>",
                "<RegistrationInfo><Date>2026-12-03T10:00:00</Date><Author>PC\\person</Author>"
            ),
            &wanted
        ));
    }

    #[test]
    fn a_definition_of_another_build_is_another_definition() {
        let wanted = companion(COMPANION);
        // Before the companion came back by itself: no time trigger repeating every minute.
        let start = REGISTERED.find("<TimeTrigger>").unwrap();
        let end = REGISTERED.find("</Triggers>").unwrap();
        let without = format!("{}{}", &REGISTERED[..start], &REGISTERED[end..]);
        assert!(!same(&without, &wanted));
        // Another interval, another program, an argument more, another priority, a setting turned on.
        for (from, to) in [
            (
                "PT1M</Interval>\r\n</Repetition>",
                "PT5M</Interval>\r\n</Repetition>",
            ),
            (r"bin\devtabd.exe", r"bin\old\devtabd.exe"),
            (
                "</Command>",
                "</Command><Arguments>--foreground</Arguments>",
            ),
            (
                "<RestartOnFailure>",
                "<Priority>4</Priority><RestartOnFailure>",
            ),
            ("<IdleSettings>", "<Hidden>true</Hidden><IdleSettings>"),
        ] {
            assert!(REGISTERED.contains(from), "{from}");
            assert!(!same(&REGISTERED.replacen(from, to, 1), &wanted), "{to}");
        }
        // A trigger less (the sign-in's says nothing but its account, which is not compared) or more than this build
        // defines.
        let start = REGISTERED.find("<LogonTrigger>").unwrap();
        let end = REGISTERED.find("<TimeTrigger>").unwrap();
        let without = format!("{}{}", &REGISTERED[..start], &REGISTERED[end..]);
        assert!(!same(&without, &wanted));
        let more = REGISTERED.replace(
            "</Triggers>",
            "<BootTrigger><Enabled>true</Enabled></BootTrigger>\r\n</Triggers>",
        );
        assert!(!same(&more, &wanted));
        // An element at its default written out is no difference; at another value it is.
        assert!(same(
            &REGISTERED.replace("<IdleSettings>", "<Enabled>true</Enabled><IdleSettings>"),
            &wanted
        ));
        assert!(!same(
            &REGISTERED.replace("<IdleSettings>", "<Enabled>false</Enabled><IdleSettings>"),
            &wanted
        ));
    }

    #[test]
    fn the_menu_bar_s_task_is_compared_the_same_way() {
        let wanted = MENU_BAR
            .replace(
                "@MENUBAR@",
                r"C:\Users\a\AppData\Local\DevTab.Dev\bin\devtab-menubar.exe",
            )
            .replace("@STATE@", r"C:\Users\a\AppData\Local\DevTab.Dev")
            .replace("@USER@", r"PC\person");
        assert!(same(&wanted, &wanted));
        assert!(!same(&companion(COMPANION), &wanted));
    }

    #[test]
    fn a_path_outside_ascii_is_the_same_in_the_console_s_code_page() {
        let wanted = companion(COMPANION).replace("a&amp;b", "José Дима");
        // In UTF-8 (a console set to it), in a code page that has some of the characters (850: é is 0x82; read
        // as UTF-8, each such byte is a replacement character), or none (each one `?`).
        let utf8 = REGISTERED.replace("a&amp;b", "José Дима");
        let cp850 = REGISTERED.replace("a&amp;b", "Jos\u{fffd} ????");
        let none = REGISTERED.replace("a&amp;b", "Jos? ????");
        for registered in [&utf8, &cp850, &none] {
            assert!(same(registered, &wanted), "{registered}");
        }
        // Still another folder when what can be read differs.
        assert!(!same(&REGISTERED.replace("a&amp;b", "Jos? ????x"), &wanted));
    }

    #[test]
    fn a_text_that_is_not_a_definition_is_never_the_same() {
        let wanted = companion(COMPANION);
        for broken in [
            "",
            "ERROR: The system cannot find the file specified.\r\n",
            &REGISTERED[..REGISTERED.len() - 3],
            &REGISTERED.replace("</Exec>", "</Exe>"),
            &REGISTERED.replace("&amp;", "&nbsp;"),
            &REGISTERED.replace("<Task ", "<![CDATA[x]]><Task "),
        ] {
            assert!(!same(broken, &wanted), "{broken}");
        }
        assert_eq!(
            elements("<a/>"),
            Some(vec![("a".to_owned(), Some(String::new()))])
        );
        assert_eq!(
            elements("<t:a><b x=\"1\">&#x41;&#66;&lt;</b><c /></t:a>"),
            Some(vec![
                ("a/b".to_owned(), Some("AB<".to_owned())),
                ("a/c".to_owned(), Some(String::new())),
                ("a".to_owned(), None)
            ])
        );
    }
}
