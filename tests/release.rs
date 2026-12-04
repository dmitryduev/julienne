//! How this tool is released, held to: the short address runs this tool's installer or nothing, and the
//! version of dist is the one whose installer leaves other tools' files alone.
//!
//! This file is the same, byte for byte, in every tool that is released this way. docs/install.sh is what
//! https://<owner>.github.io/<tool>/install.sh serves. With a stand-in `curl` first on PATH it must ask
//! for this tool's installer, pass its arguments on, give back the installer's exit status, and run
//! nothing when the download fails, even if a whole script arrived.
#![cfg(unix)]
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

#[test]
fn the_launcher_runs_this_tools_installer_or_nothing() {
    let launcher = concat!(env!("CARGO_MANIFEST_DIR"), "/docs/install.sh");
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("launcher");
    fs::create_dir_all(&dir).unwrap();
    // The stand-in "downloads" a script that says how curl was called and what the script itself
    // was given, and exits 7. Then curl exits as CURL_EXIT says.
    let stand_in = r#"#!/bin/sh
cat <<EOF
printf '%s\n' "curl $* | installer \$# \$* | a\tb"
exit 7
EOF
exit "$CURL_EXIT"
"#;
    fs::write(dir.join("curl"), stand_in).unwrap();
    fs::set_permissions(dir.join("curl"), fs::Permissions::from_mode(0o755)).unwrap();
    let run = |curl_exit: &str| {
        let out = Command::new("/bin/sh")
            .arg(launcher)
            .args(["-q", "a b"])
            .env("PATH", format!("{}:/usr/bin:/bin", dir.display()))
            .env("CURL_EXIT", curl_exit)
            .output()
            .unwrap();
        (String::from_utf8_lossy(&out.stdout).into_owned(), out.status.code())
    };
    let (repository, name) = (env!("CARGO_PKG_REPOSITORY"), env!("CARGO_PKG_NAME"));
    let url = format!("{repository}/releases/latest/download/{name}-installer.sh");
    let ran = format!("curl --proto =https --tlsv1.2 -fsSL {url} | installer 2 -q a b | a\\tb\n");
    assert_eq!(run("0"), (ran, Some(7)));
    assert_eq!(run("22"), (String::new(), Some(1)));
    let text = fs::read_to_string(launcher).unwrap();
    let last = "}\n{ main \"$@\"; }\n";
    assert!(text.ends_with(last), "everything is in main, called on the last line, in braces");
}

#[test]
fn the_installer_comes_from_the_dist_that_leaves_other_tools_alone() {
    let pinned = include_str!("../dist-workspace.toml").contains("\ncargo-dist-version = \"0.32.0\"\n");
    assert!(
        pinned,
        "dist-workspace.toml no longer pins dist 0.32.0. The installers of later versions delete other \
         tools' files (uv's ~/.local/bin/env) and rewrite the shell start-up files that read them, and \
         `dist init` moves the pin without saying so. Before changing it, read \
         https://github.com/dmitryduev/homebrew-tap#releasing"
    );
}
