//! Where this tool puts things at runtime.
//!
//! One module because there were two copies of the answer: `main::runtime_dir`
//! and `index::hook_dir` were byte-identical functions under different names,
//! each with its own callers, and neither knew about the other. Two spellings of
//! one directory is the kind of duplicate that survives indefinitely, because
//! nothing ever disagrees until somebody changes one of them.
//!
//! Nothing here is configurable except the socket, and that only so the test
//! suite can point a client at a path nothing is listening on.

use std::path::{Path, PathBuf};

use crate::env;

/// The per-user runtime directory for this tool.
///
/// `XDG_RUNTIME_DIR` first, which on a normal login is a tmpfs the session owns
/// and the system clears on logout: exactly right for hook state and a socket,
/// neither of which should outlive the session that made them.
///
/// Then `/run/user/<uid>`, the directory systemd would have named, when it is
/// there and ours. Not every way in sets the variable: Tailscale SSH starts a
/// remote command without it, so another host's `index-dump` read an empty
/// `/tmp/taimux` and answered nothing, while this host's own sessions had
/// indexed 8 MB under `/run/user`. A host answers about itself from whatever
/// shell its caller lands in, so it has to find its state from any of them.
///
/// `TMPDIR` then `/tmp` are the fallbacks for a context that has no session at
/// all, such as a container.
pub fn runtime_dir() -> PathBuf {
    runtime_base(Path::new("/run/user")).join("taimux")
}

/// [`runtime_dir`]'s answer, less the `taimux`, with systemd's root passed in
/// so a test is not at the mercy of the machine it runs on.
fn runtime_base(run_user: &Path) -> PathBuf {
    if let Some(x) = std::env::var_os("XDG_RUNTIME_DIR") {
        return PathBuf::from(x);
    }
    if let Some(d) = own_dir_under(run_user) {
        return d;
    }
    std::env::var_os("TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

/// `<root>/<uid>`, when it is a directory this user owns. The owner is checked,
/// not assumed: a directory someone else made under that name is no place for
/// this user's socket.
fn own_dir_under(root: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    // /proc/self belongs to the effective uid, which is what owns the files.
    let uid = std::fs::metadata("/proc/self").ok()?.uid();
    let d = root.join(uid.to_string());
    let m = std::fs::metadata(&d).ok()?;
    (m.is_dir() && m.uid() == uid).then_some(d)
}

/// Where this tool keeps what has to outlive a boot: `$XDG_STATE_HOME/taimux`,
/// else `~/.local/state/taimux`, the directory the XDG spec names for it.
///
/// Almost nothing goes here. Everything else taimux keeps is rebuilt from the
/// panes and the conversations on disk in one pass, so it belongs in the runtime
/// directory and dies with the session. What a pass cannot rebuild is what tmux
/// forgets: which window a conversation used to run in, which is worth most
/// right after a reboot, once tmux-resurrect has brought the windows back by
/// name and every pane id has changed (see `place`).
pub fn state_dir() -> PathBuf {
    if let Some(x) = std::env::var_os("XDG_STATE_HOME").filter(|x| !x.is_empty()) {
        return PathBuf::from(x).join("taimux");
    }
    PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/".into()))
        .join(".local/state/taimux")
}

/// The daemon's socket.
///
/// Overridable because the suite needs to point a client at a path nothing is
/// listening on, which is the state on every host that has never run a daemon
/// and the case the fallback-to-in-process path exists for.
pub fn socket_path() -> PathBuf {
    env::var("TAIMUX_SOCKET")
        .map(PathBuf::from)
        .unwrap_or_else(|| runtime_dir().join("sock"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_runtime_dir_prefers_xdg_then_run_user_then_tmpdir_then_tmp() {
        let _g = env::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (xdg, tmp) = (
            std::env::var_os("XDG_RUNTIME_DIR"),
            std::env::var_os("TMPDIR"),
        );
        // A stand-in for /run/user, holding a directory named after this uid.
        let root = std::env::temp_dir().join(format!("taimux-run-user-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let uid = {
            use std::os::unix::fs::MetadataExt;
            std::fs::metadata("/proc/self").unwrap().uid()
        };
        let mine = root.join(uid.to_string());
        std::fs::create_dir_all(&mine).unwrap();

        std::env::set_var("XDG_RUNTIME_DIR", "/run/user/9");
        std::env::set_var("TMPDIR", "/var/tmp");
        assert_eq!(runtime_base(&root), PathBuf::from("/run/user/9"));
        assert_eq!(runtime_dir(), PathBuf::from("/run/user/9/taimux"));

        // No XDG_RUNTIME_DIR, the way Tailscale SSH starts a command: the
        // directory systemd made for this user is found anyway.
        std::env::remove_var("XDG_RUNTIME_DIR");
        assert_eq!(runtime_base(&root), mine);

        // …and only when it is there.
        let nowhere = root.join("nowhere");
        assert_eq!(runtime_base(&nowhere), PathBuf::from("/var/tmp"));

        std::env::remove_var("TMPDIR");
        assert_eq!(runtime_base(&nowhere), PathBuf::from("/tmp"));

        // A plain FILE under that name is not a directory to put a socket in.
        std::fs::remove_dir(&mine).unwrap();
        std::fs::write(&mine, b"").unwrap();
        assert_eq!(runtime_base(&root), PathBuf::from("/tmp"));
        let _ = std::fs::remove_dir_all(&root);

        match xdg {
            Some(v) => std::env::set_var("XDG_RUNTIME_DIR", v),
            None => std::env::remove_var("XDG_RUNTIME_DIR"),
        }
        match tmp {
            Some(v) => std::env::set_var("TMPDIR", v),
            None => std::env::remove_var("TMPDIR"),
        }
    }

    #[test]
    fn the_socket_sits_in_the_runtime_dir_unless_overridden() {
        let _g = env::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let had = std::env::var_os("TAIMUX_SOCKET");

        std::env::remove_var("TAIMUX_SOCKET");
        assert_eq!(socket_path(), runtime_dir().join("sock"));

        std::env::set_var("TAIMUX_SOCKET", "/nowhere/sock");
        assert_eq!(socket_path(), PathBuf::from("/nowhere/sock"));

        match had {
            Some(v) => std::env::set_var("TAIMUX_SOCKET", v),
            None => std::env::remove_var("TAIMUX_SOCKET"),
        }
    }
}
