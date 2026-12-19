//! What every unix (macOS, Linux) answers the same way: the home folder's variable, the shape of an absolute path,
//! and where an install puts the command `devtab` for the person's shells. Windows has its own answers in
//! `windows.rs`.

/// The variables that name the home folder, in order.
pub const HOME_VARIABLES: &[&str] = &["HOME"];

/// The link to the installed `devtab` in the person's own folder of commands, `~/.local/bin`, which the install
/// script (`packaging/install.sh.in`) and `packaging/install-dev.sh` make.
pub const COMMAND_LINK_IN_HOME: &str = ".local/bin/devtab";

/// The shells' startup files, relative to the home folder, the install script may add `~/.local/bin` to `PATH` in:
/// zsh's (also under `ZDOTDIR`), bash's, the one every other shell reads, and fish's file of its own (under
/// `XDG_CONFIG_HOME` too).
pub const STARTUP_FILES_IN_HOME: &[&str] = &[
    ".zshrc",
    ".bashrc",
    ".bash_profile",
    ".bash_login",
    ".profile",
    ".config/fish/conf.d/devtab.fish",
];

/// Whether `path` has the shape of an absolute path of this system: it starts with `/`.
pub fn check_absolute(path: &str) -> Result<(), &'static str> {
    if path.starts_with('/') {
        Ok(())
    } else {
        Err("the path is not absolute; give the file's full path")
    }
}

/// The path a `file:` address or a link names, from its decoded path part: on unix the same text.
pub fn path_of_url_path(decoded: String) -> String {
    decoded
}

/// The path part of a link for an absolute path: on unix the same text.
pub fn url_path_of(path: &str) -> std::borrow::Cow<'_, str> {
    std::borrow::Cow::Borrowed(path)
}

/// The segments of an absolute path that passed [`check_absolute`], after its root.
pub fn path_segments(path: &str) -> impl Iterator<Item = &str> {
    path[1..].split('/')
}

/// The user id of the owner of the home folder (the person the relay and the command line run as).
pub fn user_id(home: &std::path::Path) -> Option<u32> {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::metadata(home).ok().map(|m| m.uid())
}

/// The canonical form of a path (every link resolved, absolute): the standard library's.
pub fn canonicalize(path: impl AsRef<std::path::Path>) -> std::io::Result<std::path::PathBuf> {
    std::fs::canonicalize(path)
}

/// `options` that create a file with the permission bits `mode` (the umask still applies).
pub fn with_mode(options: &mut std::fs::OpenOptions, mode: u32) -> &mut std::fs::OpenOptions {
    use std::os::unix::fs::OpenOptionsExt as _;
    options.mode(mode)
}

/// Creates `dir` and its parents, `dir` with the permission bits `mode`.
pub fn create_dirs_with_mode(dir: &std::path::Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt as _;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(mode)
        .create(dir)
}

/// Gives the file at `path` the permission bits `mode`.
pub fn set_mode(path: &std::path::Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

/// The permission bits of a file (`mode & 0o777`).
pub fn mode_bits(meta: &std::fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt as _;
    meta.permissions().mode() & 0o777
}

/// The file name of the program `name`: on unix the name itself.
pub fn exe_name(name: &str) -> String {
    name.to_owned()
}

/// Whether `meta` (followed) is a regular file someone may execute.
pub fn is_executable(_path: &std::path::Path, meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    meta.is_file() && meta.permissions().mode() & 0o111 != 0
}
