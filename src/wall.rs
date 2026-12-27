//! The wall around everything an agent runs. Inside it, only the project and
//! read-only system programs exist, and there is no internet unless allowed.
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;

pub const MISSING: &str = "The safety wall isn't installed. On the Pi, run: sudo apt install bubblewrap passt";

/// Parts of /etc that programs need. Nothing private is in here.
const ETC: [&str; 14] = ["alternatives", "ssl/certs", "ssl/openssl.cnf", "ca-certificates", "ld.so.cache", "ld.so.conf", "ld.so.conf.d",
    "passwd", "group", "nsswitch.conf", "hosts", "resolv.conf", "localtime", "mime.types"];

/// A command that starts behind the wall. `extra` is one more writable folder.
pub fn command(project: &Path, extra: Option<&Path>, online: bool, env: &[(&str, &str)]) -> Command {
    let mut c = if online {
        // Its own network: the internet works, but this machine's private ports don't exist.
        let mut c = Command::new("pasta");
        c.args(["--quiet", "--config-net", "--no-map-gw", "-t", "none", "-u", "none", "-T", "none", "-U", "none", "--", "bwrap"]);
        c
    } else {
        Command::new("bwrap")
    };
    let net = if online { &["--unshare-ipc", "--unshare-pid", "--unshare-uts", "--unshare-cgroup-try"][..] } else { &["--unshare-all"][..] };
    c.args(net).args(["--unshare-user", "--disable-userns", "--uid", "1000", "--gid", "1000", "--cap-drop", "ALL",
        "--die-with-parent", "--new-session", "--hostname", "wall", "--clearenv",
        "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin", "--symlink", "usr/sbin", "/sbin", "--symlink", "usr/lib", "/lib",
        "--ro-bind-try", "/lib64", "/lib64", "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp", "--dir", "/tmp/home"]);
    for e in ETC { let p = format!("/etc/{e}"); c.args(["--ro-bind-try", &p, &p]); }
    for (k, v) in [("PATH", "/usr/local/bin:/usr/bin:/bin"), ("HOME", "/tmp/home"), ("LANG", "C.UTF-8"), ("TERM", "dumb")].iter().chain(env) {
        c.args(["--setenv", k, v]);
    }
    for dir in extra.into_iter().chain([project]) { c.arg("--bind").arg(dir).arg(dir); }
    c.arg("--chdir").arg(project).arg("--");
    c
}

/// `agentos wall PROJECT offline|online COMMAND`
pub fn enter(args: &[String]) -> i32 {
    use std::os::unix::process::CommandExt;
    let [project, net, line] = args else { eprintln!("wall: wrong arguments"); return 126 };
    let e = command(Path::new(project), None, net == "online", &[]).args(["bash", "-c", line]).exec();
    eprintln!("{MISSING} ({e})");
    126
}

/// An agent asks for internet by starting a command with "online ".
pub fn split(line: &str) -> (bool, &str) {
    match line.trim_start().strip_prefix("online ") { Some(rest) => (true, rest), None => (false, line) }
}

fn quote(s: &str) -> String { format!("'{}'", s.replace('\'', r"'\''")) }

/// What Claude Code is really told to run once a tool is allowed.
pub fn wrap(program: &Path, project: &Path, tool: &str, input: &Value) -> Value {
    if tool != "Bash" { return input.clone(); }
    let (online, line) = split(input["command"].as_str().unwrap_or(""));
    let mut out = json!({"command": format!("{} wall {} {} {}", quote(&program.to_string_lossy()),
        quote(&project.to_string_lossy()), if online { "online" } else { "offline" }, quote(line))});
    // Only pass on fields we understand, so none can switch the wall off.
    for k in ["description", "timeout"] { if !input[k].is_null() { out[k] = input[k].clone(); } }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_cannot_escape_the_quotes() {
        let nasty = "echo 'a'; $(touch /x) `id` \"b\" \\ '\\'' \n echo \"$HOME\"";
        let v = wrap(Path::new("/bin/echo"), Path::new("/p q"), "Bash", &json!({"command": nasty, "dangerouslyDisableSandbox": true, "run_in_background": true}));
        assert_eq!(v.as_object().unwrap().len(), 1, "unknown fields are dropped");
        let out = Command::new("bash").args(["-c", v["command"].as_str().unwrap()]).output().unwrap();
        assert_eq!(String::from_utf8(out.stdout).unwrap(), format!("wall /p q offline {nasty}\n"));
    }

    #[test]
    fn online_is_explicit() {
        assert_eq!(split("online pip install x"), (true, "pip install x"));
        assert_eq!(split("onlinepip x"), (false, "onlinepip x"));
        assert_eq!(split("echo online x"), (false, "echo online x"));
    }
}
