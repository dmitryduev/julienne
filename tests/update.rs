//! `update` from the outside: the program itself, with a `curl` and an `sh` of the test's own.
//!
//! This file is the same, byte for byte, in every tool that is released this way, as is src/update.rs,
//! which it tests. It names the tool only as Cargo does, and finds the program by the package's name.
//!
//! The program is run with nothing in its environment but what is written here, and with a PATH of one
//! folder that holds two programs, both written here: a `curl` that answers as GitHub would, and an `sh`
//! that takes the installer, runs nothing, and leaves the receipt an installer would. Both write down what
//! they were asked. So no test here can reach a network or install anything, whatever becomes of the code
//! that is being tested.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;

const NAME: &str = env!("CARGO_PKG_NAME");
const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
/// The program under test: the binary that has the package's name.
const PROGRAM: &str = env!(concat!("CARGO_BIN_EXE_", env!("CARGO_PKG_NAME")));
/// What the stand-in for curl serves as the installer of a release.
const INSTALLER: &str = "#!/bin/sh\n# the installer of v99.0.0\necho installing\n";

/// One of the installer's variables for this tool: NEBO_INSTALL_DIR for nebo.
fn var(what: &str) -> String {
    format!("{}_{what}", NAME.to_ascii_uppercase().replace('-', "_"))
}

/// The folder the program under test is in.
fn here() -> &'static Path {
    Path::new(PROGRAM).parent().unwrap()
}

/// A scene: a folder of the test's own under the build's temporary folder, with the two stand-ins in
/// `bin`, an empty `tmp`, and in `config` the receipt of an installer that installed into `receipt_for`.
/// Four files in it say what happens next: `latest` (the tag GitHub names, or none), `download` (what
/// becomes of the download: ok, 404, page, note, cut, big), `ending` (the installer's exit status, or
/// deaf: gone before it has read anything, saying all is well) and `installs` (the version its receipt
/// will name, which may be empty, or nothing: it writes none).
/// `calls` is where the stand-ins write down how they were started, and `given` is what sh was handed.
fn scene(name: &str, receipt_for: Option<&Path>) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("update-{name}"));
    let _ = std::fs::remove_dir_all(&home);
    for dir in ["bin", "tmp", &format!("config/{NAME}")] {
        std::fs::create_dir_all(home.join(dir)).unwrap();
    }
    if let Some(folder) = receipt_for {
        // (dist writes more into it, and in another order from one version to the next)
        let folder = folder.display();
        let receipt = format!(r#"{{"install_layout":"flat","install_prefix":"{folder}","version":"0.0.9"}}"#);
        std::fs::write(home.join(format!("config/{NAME}/{NAME}-receipt.json")), receipt).unwrap();
    }
    next(&home, "v99.0.0", "ok", "0");
    // Only what a shell has built in: there is nothing else on the PATH. A page that is not there is
    // nothing and exit status 22 with --fail, as the real curl has it, and the error page without.
    let curl = format!(
        r#"#!/bin/sh
echo "curl $*" >> '{home}/calls'
read -r latest < '{home}/latest'
read -r download < '{home}/download'
case " $* " in
*" --head "*) [ "$latest" = none ] || at="/tag/$latest"
    printf 'HTTP/2 302 \r\nserver: stand-in\r\nlocation: {REPOSITORY}/releases%s\r\n\r\n' "$at" ;;
*) case "$download" in
    ok) printf '%s' '{INSTALLER}' ;;
    cut) printf '#!/bin/sh\n# the installer of'; echo 'curl: (18) transfer closed' >&2; exit 18 ;;
    big) echo '#!/bin/sh'; n=0
        while [ $n -lt 5000 ]; do echo ': a line of a long, long installer, which no pipe holds whole'; n=$((n + 1)); done ;;
    404) case " $* " in *" --fail "*) echo 'curl: (22) 404' >&2; exit 22 ;; *) echo 'Not Found' ;; esac ;;
    page) echo '<html>Please sign in to the hotel network</html>' ;;
    note) echo '# not a script' ;;
    esac ;;
esac
"#,
        home = home.display()
    );
    let sh = format!(
        r#"#!/bin/sh
read -r ending < '{home}/ending'
read -r installs < '{home}/installs'
[ "$ending" = deaf ] && exit 0
echo "sh $* {dir}=${dir} {quiet}=${quiet}" >> '{home}/calls'
while IFS= read -r line; do printf '%s\n' "$line"; done > '{home}/given'
[ "$ending" = 0 ] || exit "$ending"
[ "$installs" = nothing ] || [ "${no_update}${unmanaged}" ] && exit 0
printf '{{"install_layout":"flat","install_prefix":"%s","provider":{{"version":"0.32.0"}},"version":"%s"}}' \
    "${dir}" "$installs" > "${{XDG_CONFIG_HOME:-$HOME/.config}}/{NAME}/{NAME}-receipt.json"
"#,
        home = home.display(),
        dir = var("INSTALL_DIR"),
        quiet = var("NO_MODIFY_PATH"),
        no_update = var("DISABLE_UPDATE"),
        unmanaged = var("UNMANAGED_INSTALL")
    );
    for (program, script) in [("curl", curl), ("sh", sh)] {
        let program = home.join("bin").join(program);
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    home
}

/// What a run came to: its exit status, what it said, what it complained of.
type Outcome = (Option<i32>, String, String);

/// Run the program at `program` in a scene, with `more` in its environment.
fn run_at(program: &Path, home: &Path, args: &[&str], more: &[(&str, &str)]) -> Outcome {
    let mut command = Command::new(program);
    // nothing of the developer's own reaches it: no setting that keeps it offline, no mirror, no HOME
    command.args(args).env_clear().env("PATH", home.join("bin")).env("TMPDIR", home.join("tmp"));
    command.env("XDG_CONFIG_HOME", home.join("config"));
    // a tool that can change something outside its own folders has a lock for its tests, named like this
    command.env(var("LOCK_DESKTOP"), "1");
    // what makes dist's installer write no receipt, as somebody who installed that way may still have it
    // set: the stand-in for sh writes none either if it gets to hear of one of them
    command.env(var("DISABLE_UPDATE"), "1").env(var("UNMANAGED_INSTALL"), home.join("bin"));
    let out = command.envs(more.iter().copied()).output().unwrap();
    (out.status.code(), String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap())
}

fn run(home: &Path, args: &[&str]) -> Outcome {
    run_at(Path::new(PROGRAM), home, args, &[])
}

/// What the stand-ins wrote down, a line a start.
fn calls(home: &Path) -> Vec<String> {
    std::fs::read_to_string(home.join("calls")).unwrap_or_default().lines().map(str::to_string).collect()
}

/// Set the scene for the next run, and forget what was written down.
fn next(home: &Path, latest: &str, download: &str, ending: &str) {
    let scene = [("latest", latest), ("download", download), ("ending", ending), ("installs", "99.0.0")];
    for (file, text) in scene {
        std::fs::write(home.join(file), text).unwrap();
    }
    for file in ["calls", "given"] {
        let _ = std::fs::remove_file(home.join(file));
    }
}

/// Every file under the folders that an update might leave something in.
fn files(home: &Path) -> Vec<String> {
    let mut all = Vec::new();
    for dir in ["tmp", "config", &format!("config/{NAME}")] {
        for entry in std::fs::read_dir(home.join(dir)).unwrap() {
            all.push(format!("{dir}/{}", entry.unwrap().file_name().to_string_lossy()));
        }
    }
    all.sort();
    all
}

/// curl's arguments on every request to github.com, as the stand-in writes them down.
fn curl() -> String {
    let agent = format!("{NAME}/{VERSION} (+{REPOSITORY})");
    format!("curl --disable -sS --user-agent {agent} --max-time 120 --proto =https --tlsv1.2")
}

#[test]
fn a_copy_the_installer_did_not_put_there_is_left_alone() {
    // no receipt; a receipt for another folder; for the folder above; for one that is not there
    let folders = [None, Some(Path::new("/usr/bin")), here().parent(), Some(Path::new("/no/such"))];
    for (n, receipt_for) in folders.into_iter().enumerate() {
        let home = scene(&format!("not-the-installers-{n}"), receipt_for);
        for args in [&["update"][..], &["update", "--check"]] {
            let (code, said, err) = run(&home, args);
            assert_eq!((code, said.as_str()), (Some(1), ""), "{receipt_for:?} {args:?}: {err}");
            let refusal = format!(
                "{NAME}: this {NAME} ({PROGRAM}) was not put there by its installer, and `{NAME} update` \
                 leaves it alone: update it the way it was installed (Homebrew: brew upgrade {NAME})\n"
            );
            assert_eq!(err, refusal, "{receipt_for:?} {args:?}");
        }
        assert_eq!(calls(&home), Vec::<String>::new(), "{receipt_for:?}: somebody was asked");
        std::fs::remove_dir_all(&home).unwrap();
    }
    // something that is not a receipt where the receipt would be
    let home = scene("not-the-installers-garbage", None);
    std::fs::write(home.join(format!("config/{NAME}/{NAME}-receipt.json")), "garbage").unwrap();
    let (code, _, err) = run(&home, &["update"]);
    assert!(code == Some(1) && err.contains("was not put there by its installer"), "{err}");
    std::fs::remove_dir_all(&home).unwrap();
    // a copy somewhere else, with a receipt that is about the first one: the same, also through a link
    let home = scene("not-the-installers-copy", Some(here()));
    let copy = home.join("elsewhere").join(NAME);
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::copy(PROGRAM, &copy).unwrap();
    std::os::unix::fs::symlink(&copy, home.join("link")).unwrap();
    for copy in [copy, home.join("link")] {
        let (code, _, err) = run_at(&copy, &home, &["update"], &[]);
        assert!(code == Some(1) && err.contains("was not put there by its installer"), "{err}");
    }
    assert_eq!(calls(&home), Vec::<String>::new());
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn check_asks_once_and_only_says() {
    let home = scene("check", Some(here()));
    let latest = format!("{} --head {REPOSITORY}/releases/latest", curl());
    // a later release, this one, an earlier one: one request each time, and nothing downloaded or run
    let out = format!("{NAME} v99.0.0 is out, and this is {VERSION}: `{NAME} update` installs it\n");
    let up_to_date = |tag: &str| format!("{NAME} {VERSION} is up to date: the latest release is {tag}\n");
    let this = format!("v{VERSION}");
    for (tag, news) in [("v99.0.0", out), (&this, up_to_date(&this)), ("v0.0.1", up_to_date("v0.0.1"))] {
        next(&home, tag, "ok", "0");
        assert_eq!(run(&home, &["update", "--check"]), (Some(0), news, String::new()), "{tag}");
        assert_eq!(calls(&home), [latest.as_str()], "{tag}");
    }
    // no release yet (GitHub sends the visitor to the list); a tag that is no version, or more than a tag
    for tag in ["none", "nightly", "v99.0.0-rc/../../elsewhere", "v99.0.0?x=1"] {
        next(&home, tag, "ok", "0");
        for args in [&["update"][..], &["update", "--check"]] {
            let (code, said, err) = run(&home, args);
            assert_eq!((code, said.as_str()), (Some(1), ""), "{tag}: {err}");
            assert!(err.contains("/releases/latest did not say which release is the latest"), "{tag} {err}");
        }
        assert_eq!(calls(&home), [latest.as_str(); 2], "{tag}");
    }
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn update_downloads_the_installer_and_then_hands_it_to_sh() {
    let home = scene("whole", Some(here()));
    let before = files(&home);
    assert_eq!(before, [format!("config/{NAME}"), format!("config/{NAME}/{NAME}-receipt.json")]);
    let ran = |home: &Path| calls(home).iter().any(|call| call.starts_with("sh"));
    // Two requests, each as written here; then sh, with the script on its standard input (`-s`), told to
    // install into the folder of the receipt and to leave the shell start-up files alone. What sh was
    // given is what was served, to the byte, and it was never a file: not in the temporary folder, not
    // beside the receipt.
    let (code, said, err) = run(&home, &["update"]);
    assert_eq!((code, err.as_str()), (Some(0), ""), "{said}");
    let (into, curl) = (here().display(), curl());
    let changed = format!("What changed: {REPOSITORY}/releases/tag/v99.0.0");
    assert_eq!(said, format!("{NAME} {VERSION} is now v99.0.0, in {into}. {changed}\n"));
    let expected = [
        format!("{curl} --head {REPOSITORY}/releases/latest"),
        format!("{curl} --fail --location {REPOSITORY}/releases/download/v99.0.0/{NAME}-installer.sh"),
        format!("sh -s {}={into} {}=1", var("INSTALL_DIR"), var("NO_MODIFY_PATH")),
    ];
    assert_eq!(calls(&home), expected);
    assert_eq!(std::fs::read_to_string(home.join("given")).unwrap(), INSTALLER);
    assert_eq!(files(&home), before);

    // the latest release is this one, or an earlier one: nothing is downloaded and nothing is run
    for tag in [format!("v{VERSION}"), "v0.0.1".to_string()] {
        next(&home, &tag, "ok", "0");
        let (code, said, err) = run(&home, &["update"]);
        assert_eq!((code, err.as_str()), (Some(0), ""), "{tag}");
        assert_eq!(said, format!("{NAME} {VERSION} is up to date: the latest release is {tag}\n"));
        assert_eq!(calls(&home), expected[..1], "{tag}");
        assert!(!ran(&home), "{tag}: sh was run");
    }
    // The download fails: the installer is not where the release says; the download is cut off half way;
    // something answers in GitHub's place with a page of its own, or with a line that only starts like a
    // script, and says all is well. Nothing is run.
    let why = [
        ("404", "curl: exit status: 22"),
        ("cut", "curl: exit status: 18"),
        ("page", "not a script"),
        ("note", "not a script"),
    ];
    for (download, why) in why {
        next(&home, "v99.0.0", download, "0");
        let (code, said, err) = run(&home, &["update"]);
        assert_eq!((code, said.as_str()), (Some(1), ""), "{download}: {err}");
        assert!(err.contains(why), "{download}: {err}");
        assert_eq!(calls(&home), expected[..2], "{download}");
        assert!(!ran(&home), "{download}: sh was run");
    }
    // the installer fails: so does the update, and it does not say otherwise
    next(&home, "v99.0.0", "ok", "3");
    let (code, said, err) = run(&home, &["update"]);
    assert_eq!((code, said.as_str()), (Some(1), ""), "{err}");
    let look = format!("`{NAME} --version` says what is there now\n");
    assert!(err.contains("the installer of v99.0.0 did not finish (exit status: 3)"), "{err}");
    assert!(err.ends_with(&look), "{err}");
    // sh is gone before it has read a long script: the same, in words, and not a death of a broken pipe
    next(&home, "v99.0.0", "big", "deaf");
    let (code, said, err) = run(&home, &["update"]);
    assert_eq!((code, said.as_str()), (Some(1), ""), "{err}");
    assert!(err.contains("the installer of v99.0.0 did not finish"), "{err}");
    // The installer says all is well, and the receipt does not: the release named v99.0.0 held the files
    // of another version, an earlier one or a later; or the installer wrote no receipt, and the one of the
    // run before is still there; or its receipt names no version at all. The update is not said to be done.
    let receipts = [("0.0.9", "0.0.9"), ("nothing", "0.0.9"), ("100.0.0", "100.0.0"), ("", "no version")];
    for (installs, names) in receipts {
        next(&home, "v99.0.0", "ok", "0");
        std::fs::write(home.join("installs"), installs).unwrap();
        let (code, said, err) = run(&home, &["update"]);
        assert_eq!((code, said.as_str()), (Some(1), ""), "{installs:?}: {err}");
        let why = format!("the installer of v99.0.0 ran, but its receipt names {names}: ");
        assert!(err.contains(&why) && err.ends_with(&look), "{installs:?}: {err}");
    }
    assert_eq!(files(&home), before);
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn the_receipt_is_found_as_the_installer_leaves_it() {
    // under ~/.config when XDG_CONFIG_HOME is not set or is empty; and naming the folder in a roundabout
    // way, as the installer does when XDG_DATA_HOME is set; and with the program started through a link
    let home = scene("receipt", None);
    let (here, folder) = (here().display(), here().file_name().unwrap().to_string_lossy());
    let roundabout = format!(r#"{{"install_prefix":"{here}/../{folder}","install_layout":"flat"}}"#);
    std::fs::create_dir_all(home.join(format!(".config/{NAME}"))).unwrap();
    std::fs::write(home.join(format!(".config/{NAME}/{NAME}-receipt.json")), roundabout).unwrap();
    std::os::unix::fs::symlink(PROGRAM, home.join("link")).unwrap();
    let at_home = home.display().to_string();
    for program in [Path::new(PROGRAM), &home.join("link")] {
        for xdg in ["", "/no/such/folder"] {
            let more = [("HOME", at_home.as_str()), ("XDG_CONFIG_HOME", xdg)];
            let (code, said, err) = run_at(program, &home, &["update", "--check"], &more);
            assert_eq!(code, Some(if xdg.is_empty() { 0 } else { 1 }), "{xdg:?}: {said}{err}");
            assert_eq!(said.contains("v99.0.0 is out"), xdg.is_empty(), "{xdg:?}: {said}{err}");
        }
    }
    // a whole update tells the installer the folder as the receipt names it, not as it resolves
    let more = [("HOME", at_home.as_str()), ("XDG_CONFIG_HOME", "")];
    let (code, _, err) = run_at(Path::new(PROGRAM), &home, &["update"], &more);
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let told = format!("sh -s {}={here}/../{folder} {}=1", var("INSTALL_DIR"), var("NO_MODIFY_PATH"));
    assert_eq!(calls(&home).last(), Some(&told));
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn another_base_is_asked_when_the_installers_variable_names_one() {
    // said aloud, and without the https rule: this is how a release is rehearsed against a local server
    let home = scene("base", Some(here()));
    let key = var("INSTALLER_GITHUB_BASE_URL");
    let path = REPOSITORY.trim_start_matches("https://github.com/");
    let (code, said, err) = run_at(Path::new(PROGRAM), &home, &["update"], &[(&key, "http://127.0.0.1:9/")]);
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(err, format!("{NAME}: asking http://127.0.0.1:9/ in place of https://github.com ({key})\n"));
    let repo = format!("http://127.0.0.1:9/{path}");
    assert!(said.ends_with(&format!("What changed: {repo}/releases/tag/v99.0.0\n")), "{said}");
    let curl = curl().replace(" --proto =https --tlsv1.2", "");
    let expected = [
        format!("{curl} --head {repo}/releases/latest"),
        format!("{curl} --fail --location {repo}/releases/download/v99.0.0/{NAME}-installer.sh"),
    ];
    assert_eq!(calls(&home)[..2], expected);
    // the variable set and empty names none: github.com is asked, and nothing is said of it
    next(&home, "v99.0.0", "ok", "0");
    let (code, _, err) = run_at(Path::new(PROGRAM), &home, &["update", "--check"], &[(&key, "")]);
    assert_eq!((code, err.as_str()), (Some(0), ""));
    assert_eq!(calls(&home), [format!("{} --head {REPOSITORY}/releases/latest", self::curl())]);
    std::fs::remove_dir_all(&home).unwrap();
}
