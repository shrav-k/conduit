//! Each engine status test makes every repository and input it reads.
#![cfg(unix)]
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

static NEXT: AtomicU64 = AtomicU64::new(0);
struct World {
    root: PathBuf,
}
impl Drop for World {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}
impl World {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "wo-engine-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let w = Self {
            root: root.canonicalize().unwrap(),
        };
        for d in ["home", "worktrees", "state", "messages", "backups"] {
            fs::create_dir(w.p(d)).unwrap();
        }
        w.write("home/gitconfig", "");
        w.git(
            "",
            &["init", "--quiet", "--bare", "-b", "main", "origin.git"],
        );
        w.git("", &["clone", "--quiet", "origin.git", "clone"]);
        w.write("clone/file", "base\n");
        let head = w.commit("initial");
        w.publish();
        w.write("state/queue.jsonl", "");
        w.write("state/ledger.jsonl", "");
        w.config(Some(
            json!({"pin":w.p("pin.json"), "backups":w.p("backups")}),
        ));
        w.pin(&head);
        w
    }
    fn p(&self, p: &str) -> PathBuf {
        self.root.join(p)
    }
    fn command(&self, name: &str) -> Command {
        let mut c = Command::new(name);
        c.env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.p("home"))
            .env("GIT_CONFIG_GLOBAL", self.p("home/gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CEILING_DIRECTORIES", &self.root)
            .env("GIT_AUTHOR_NAME", "Example")
            .env("GIT_AUTHOR_EMAIL", "example@example.invalid")
            .env("GIT_COMMITTER_NAME", "Example")
            .env("GIT_COMMITTER_EMAIL", "example@example.invalid")
            .env("GIT_EDITOR", "true")
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .current_dir(&self.root);
        c
    }
    fn git(&self, dir: &str, args: &[&str]) -> String {
        let o = self
            .command("git")
            .args(a78_coordinator::git::FIXED)
            .args(args)
            .current_dir(self.p(dir))
            .output()
            .unwrap();
        assert!(o.status.success(), "fixture git command failed");
        String::from_utf8(o.stdout).unwrap().trim().into()
    }
    fn write(&self, p: &str, s: &str) {
        let p = self.p(p);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, s).unwrap();
    }
    fn commit(&self, subject: &str) -> String {
        self.git("clone", &["add", "-A"]);
        self.git(
            "clone",
            &["commit", "--quiet", "--allow-empty", "-m", subject],
        );
        self.git("clone", &["rev-parse", "HEAD"])
    }
    fn publish(&self) {
        self.git("clone", &["push", "--quiet", "origin", "HEAD:main"]);
        self.git("clone", &["fetch", "--quiet", "origin"]);
    }
    fn config(&self, engine: Option<Value>) {
        let mut c = json!({"clone":self.p("clone"), "worktrees":self.p("worktrees"), "state":self.p("state"), "messages":self.p("messages"), "remote":"origin", "base":"main", "identity":{"name":"Example","email":"example@example.invalid"}, "python":["unused"], "gate":{"argv":["unused"],"env":{}}, "gh":["unused"], "pr_footer":"", "trailers":["Example:"]});
        if let Some(engine) = engine {
            c["engine"] = engine;
        }
        self.write("config.json", &c.to_string());
    }
    fn pin(&self, head: &str) {
        self.write("pin.json", &json!({"format":1, "commit":head, "serving_since":"2026-12-03T12:00:00Z", "previous":null, "backup":null}).to_string());
    }
    fn pin_value(&self) -> Value {
        serde_json::from_slice(&fs::read(self.p("pin.json")).unwrap()).unwrap()
    }
    fn run_args(&self, args: &[&str]) -> Output {
        self.command(env!("CARGO_BIN_EXE_wo"))
            .args(args)
            .output()
            .unwrap()
    }
    fn run(&self, json: bool) -> Output {
        let mut c = self.command(env!("CARGO_BIN_EXE_wo"));
        c.args(["engine", "status", "--config"])
            .arg(self.p("config.json"));
        if json {
            c.arg("--json");
        }
        c.output().unwrap()
    }
    #[track_caller]
    fn read(&self, json: bool, code: i32) -> String {
        let o = self.run(json);
        assert_eq!(o.status.code(), Some(code), "engine status exit");
        assert!(o.stderr.is_empty(), "engine status stderr must be empty");
        String::from_utf8(o.stdout).unwrap()
    }
    fn data(&self, code: i32) -> Value {
        serde_json::from_str(&self.read(true, code)).unwrap()
    }
    fn order(&self, id: &str, subject: &str, text: &str) -> String {
        self.write(&format!("clone/docs/work-orders/{id}-order.md"), text);
        self.commit(subject)
    }
}

#[test]
fn engine_status_up_to_date() {
    let w = World::new();
    let head = w.git("clone", &["rev-parse", "HEAD"]);
    let s = w.read(false, 0);
    assert!(s.contains("behind: up to date"));
    assert!(s.starts_with(&format!(
        "engine: running {head} since 2026-12-03T12:00:00Z; previous none; backup none\n"
    )));
    let d = w.data(0);
    assert_eq!(d["engine"]["commit"], head);
    assert_eq!(d["main"]["commit"], head);
    assert_eq!(d["behind"]["count"], 0);
    assert_eq!(d["behind"]["merges"], json!([]));
    for key in ["engine", "main", "behind"] {
        assert_eq!(d[key]["read"], true);
        assert!(d[key]["why"].is_null());
    }
    fs::remove_file(w.p("clone/.git/FETCH_HEAD")).unwrap();
    let s = w.read(false, 1);
    assert!(s.contains(&format!("main: {head} last fetched: could not read:")));
    assert!(s.contains("behind: up to date"));
    assert_eq!(w.data(1)["main"]["read"], false);
    w.git("clone", &["update-ref", "-d", "refs/remotes/origin/main"]);
    assert!(w.read(false, 1).contains("main: could not read:"));
}

#[test]
fn engine_status_counts_and_flags_the_merges_behind() {
    let w = World::new();
    let mut commits = Vec::new();
    for (id, subject, flag) in [
        ("7", "Work order 7: a (#1)", "needed"),
        ("8b", "Work order 8b: b (#2)", "one-way"),
        ("9", "Work order 9, part: c (#3)", "none"),
        ("10", "Work order 10: d (#4)", ""),
    ] {
        let line = if flag.is_empty() {
            String::new()
        } else {
            format!("- **Engine update:** {flag}. Explanation stays private.\n")
        };
        commits.push(w.order(id, subject, &format!("# Order\n\n## What follows\n{line}")));
    }
    commits.push(w.commit("Decision 4 done"));
    w.publish();
    // Build the unfetched tree locally; update only the origin's main ref.
    let unfetched = w.order(
        "11",
        "Work order 11: unfetched (#5)",
        "## What follows\n- **Engine update:** one-way.\n",
    );
    w.git("clone", &["push", "--quiet", "origin", "HEAD:unfetched"]);
    w.git("origin.git", &["update-ref", "refs/heads/main", &unfetched]);
    let s = w.read(false, 100);
    assert!(s.contains("behind: 5 commits since the running build"));
    assert!(s.contains(
        "flags: 1 one-way, 1 needed, 1 none, 1 unflagged, 1 not an order, 0 could not read"
    ));
    assert_eq!(
        s.lines()
            .filter(|l| l.starts_with("merge "))
            .collect::<Vec<_>>(),
        [
            format!("merge 8b {} (#2): one-way", commits[1]),
            format!("merge 7 {} (#1): needed", commits[0])
        ]
    );
    let raw = w.read(true, 100);
    assert!(!s.contains(&unfetched) && !raw.contains(&unfetched));
    assert!(!s.contains("Explanation") && !raw.contains("Explanation"));
    let d: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(d["behind"]["count"], 5);
    let entries = d["behind"]["merges"].as_array().unwrap();
    for (entry, commit) in entries.iter().zip(commits.iter().rev()) {
        assert_eq!(entry["commit"], *commit);
        assert!(entry["why"].is_null());
    }
    assert_eq!(
        entries
            .iter()
            .map(|e| e["flag"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["not an order", "unflagged", "none", "one-way", "needed"]
    );
    assert!(entries[0]["id"].is_null() && entries[0]["pr"].is_null());
    assert_eq!(entries[4]["id"], "7");
    assert_eq!(entries[4]["pr"], 1);
}

#[test]
fn engine_status_reads_the_flag_where_the_merge_put_it() {
    let w = World::new();
    w.order("1", "Work order 1: outside", "- **Engine update:** one-way.\n## What follows\nNext.\n## Record\n- **Engine update:** needed.\n");
    let old = w.order(
        "2",
        "Work order 2: original",
        "## What follows\n- **Engine update:** needed.\n",
    );
    w.write(
        "clone/docs/work-orders/2-order.md",
        "## What follows\n- **Engine update:** none.\n",
    );
    w.commit("Change earlier text");
    w.order(
        "3",
        "Work order 3: duplicate",
        "## What follows\n- **Engine update:** needed.\n- **Engine update:** none.\n",
    );
    w.order(
        "4",
        "Work order 4: unknown",
        "## What follows\n- **Engine update:** maybe.\n",
    );
    w.write("clone/docs/work-orders/5-other.md", "## What follows\n");
    w.order("5", "Work order 5: ambiguous", "## What follows\n");
    w.commit("Work order 6: missing text");
    w.publish();
    let d = w.data(1);
    assert_eq!(
        d["behind"]["why"],
        "git rev-list --first-parent: one or more merge flags could not be read"
    );
    let entries = d["behind"]["merges"].as_array().unwrap();
    let entry = |id: &str| entries.iter().find(|e| e["id"] == id).unwrap();
    assert_eq!(entry("1")["flag"], "unflagged");
    assert_eq!(entry("2")["flag"], "needed");
    assert_eq!(entry("2")["commit"], old);
    for (id, why) in [
        ("3", "two"),
        ("4", "word"),
        ("5", "order text"),
        ("6", "order text"),
    ] {
        assert_eq!(entry(id)["flag"], "could not read");
        assert!(entry(id)["why"].as_str().unwrap().contains(why));
    }
    let s = w.read(false, 1);
    assert!(s.contains(&format!("merge 2 {old}: needed")));
    assert!(s.contains("behind: 7 commits"));
    assert_eq!(s.lines().filter(|l| l.starts_with("merge ")).count(), 5);
    assert!(s.contains(
        "flags: 0 one-way, 1 needed, 0 none, 1 unflagged, 1 not an order, 4 could not read"
    ));
}

// Select the failing source's reason, never another field or the main timestamp.
fn failure_reason(output: &str, json: bool, source: &str) -> String {
    if json {
        let d: Value = serde_json::from_str(output).unwrap();
        assert_eq!(d[source]["read"], false);
        d[source]["why"].as_str().unwrap().to_owned()
    } else {
        let prefix = format!("{source}: could not read: ");
        output
            .lines()
            .find_map(|line| line.strip_prefix(&prefix))
            .unwrap()
            .to_owned()
    }
}

#[track_caller]
fn check_bad_pin(w: &World, source: &str, expected: &str) {
    for json in [false, true] {
        let output = w.read(json, 1);
        assert!(
            failure_reason(&output, json, source).contains(expected),
            "pin rule {expected}"
        );
        // Preserve a matching distraction outside the reason, as main's timestamp/commit did.
        // The old whole-output assertion would accept this; the source-specific one must not.
        let wrong = if json {
            let mut d: Value = serde_json::from_str(&output).unwrap();
            d[source]["why"] = json!("wrong reason");
            d["main"]["distraction"] = json!(expected);
            d.to_string()
        } else {
            let prefix = format!("{source}: could not read: ");
            let lines: Vec<_> = output
                .lines()
                .map(|line| {
                    if line.starts_with(&prefix) {
                        format!("{prefix}wrong reason")
                    } else {
                        line.to_owned()
                    }
                })
                .collect();
            format!("{}\nmain: {expected}\n", lines.join("\n"))
        };
        assert!(
            wrong.contains(expected),
            "the whole-output check would miss this wrong reason"
        );
        assert!(
            !failure_reason(&wrong, json, source).contains(expected),
            "wrong reason escaped for {expected}"
        );
    }
}

#[test]
fn engine_status_refuses_a_bad_pin() {
    let w = World::new();
    let pin = w.pin_value();
    fs::remove_file(w.p("pin.json")).unwrap();
    check_bad_pin(&w, "engine", "pin file cannot be read");
    let mut cases = Vec::new();
    for (key, value, why) in [
        ("extra", json!(true), "pin has an unknown key"),
        ("format", json!(2), "format must be 1"),
        (
            "commit",
            json!("a".repeat(12)),
            "commit must be a full 40-character hexadecimal commit",
        ),
        (
            "serving_since",
            json!("2026-12-03T12:00:00"),
            "serving_since must be UTC RFC 3339 with Z",
        ),
        (
            "serving_since",
            json!("2026-02-30T12:00:00Z"),
            "serving_since is not a real UTC date and time",
        ),
        (
            "backup",
            json!("two/components"),
            "backup must be one path component (not . or ..) or null",
        ),
        (
            "backup",
            json!(".."),
            "backup must be one path component (not . or ..) or null",
        ),
        (
            "backup",
            json!(""),
            "backup must be one path component (not . or ..) or null",
        ),
        (
            "previous",
            json!(false),
            "previous must be a full 40-character hexadecimal commit or null",
        ),
    ] {
        let mut p = pin.clone();
        p[key] = value;
        cases.push((p, "engine", why.to_owned()));
    }
    for key in ["format", "commit", "serving_since", "previous", "backup"] {
        let mut p = pin.clone();
        p.as_object_mut().unwrap().remove(key);
        cases.push((p, "engine", format!("pin is missing {key}")));
    }
    let mut p = pin.clone();
    p["commit"] = json!("a".repeat(40));
    cases.push((p, "behind", "pinned commit is not held by the clone".into()));
    let sibling = w.commit("not published");
    let mut p = pin.clone();
    p["commit"] = json!(sibling);
    cases.push((
        p,
        "behind",
        "pinned commit is not an ancestor of the last-fetched main".into(),
    ));
    for (p, source, why) in &cases {
        w.write("pin.json", &p.to_string());
        check_bad_pin(&w, source, why);
    }
    w.write("pin.json", "not JSON");
    check_bad_pin(&w, "engine", "pin is not valid JSON at line 1 column 2");
    w.write("pin.json", "[]");
    check_bad_pin(&w, "engine", "pin must be one JSON object");
    let mut p = pin;
    for time in [
        "2024-02-29T12:00:00.123Z",
        "2024-02-29t12:00:00Z",
        "2026-06-30T23:59:60Z",
        "2026-12-31T23:59:60Z",
    ] {
        p["serving_since"] = json!(time);
        w.write("pin.json", &p.to_string());
        assert_eq!(w.data(0)["engine"]["serving_since"], time);
    }
    for (time, reason) in [
        (
            "2026-12-03T12:00:00z",
            "serving_since must be UTC RFC 3339 with Z",
        ),
        (
            "2026-12-03T12:00:00.Z",
            "serving_since must be UTC RFC 3339 with Z",
        ),
        (
            "2026-12-03T24:00:00Z",
            "serving_since is not a real UTC date and time",
        ),
        (
            "2026-05-31T23:59:60Z",
            "serving_since is not a real UTC date and time",
        ),
    ] {
        p["serving_since"] = json!(time);
        w.write("pin.json", &p.to_string());
        check_bad_pin(&w, "engine", reason);
    }
    eprintln!(
        "{} bad-pin cases: both forms reject a wrong source reason despite a matching main field",
        cases.len() + 7
    );
}

#[test]
fn engine_status_reports_the_backup() {
    let w = World::new();
    let mut pin = w.pin_value();
    pin["backup"] = json!("before-switch");
    pin["previous"] = pin["commit"].clone();
    w.write("pin.json", &pin.to_string());
    fs::create_dir(w.p("backups/before-switch")).unwrap();
    for expected in ["present", "missing", "not checked", "none"] {
        match expected {
            "missing" => {
                fs::remove_dir(w.p("backups/before-switch")).unwrap();
                w.write("backups/before-switch", "not a directory");
            }
            "not checked" => w.config(Some(json!({"pin":w.p("pin.json")}))),
            "none" => {
                pin["backup"] = Value::Null;
                w.write("pin.json", &pin.to_string());
            }
            _ => {}
        }
        assert_eq!(w.data(0)["engine"]["backup_state"], expected);
        let tail = if expected == "none" {
            "backup none".into()
        } else {
            format!("backup before-switch {expected}")
        };
        assert!(w.read(false, 0).lines().next().unwrap().ends_with(&tail));
    }
}

#[test]
fn engine_status_configuration() {
    let w = World::new();
    w.config(None);
    let o = w.run(false);
    assert_eq!(o.status.code(), Some(2));
    assert!(
        String::from_utf8(o.stderr)
            .unwrap()
            .contains("engine is not configured")
    );
    for command in [vec!["status"], vec!["queue", "status"]] {
        let run = || {
            w.command(env!("CARGO_BIN_EXE_wo"))
                .args(&command)
                .arg("--config")
                .arg(w.p("config.json"))
                .output()
                .unwrap()
        };
        let before = run();
        assert_eq!(before.status.code(), Some(0));
        w.config(Some(json!({"pin":w.p("absent-pin")})));
        let after = run();
        assert_eq!(after.status.code(), Some(0));
        assert_eq!(before.stdout, after.stdout);
        w.config(None);
    }
    for (engine, why) in [
        (json!({"pin":w.p("pin.json"),"extra":true}), "unknown"),
        (json!({"pin":"relative"}), "absolute"),
        (json!({}), "pin"),
        (json!(null), "object"),
        (
            json!({"pin":w.p("pin.json"),"backups":"relative"}),
            "absolute",
        ),
    ] {
        w.config(Some(engine));
        let o = w.run(false);
        assert_eq!(o.status.code(), Some(2));
        assert!(String::from_utf8(o.stderr).unwrap().contains(why));
    }
    for args in [
        vec!["engine"],
        vec!["engine", "other"],
        vec!["engine", "status"],
        vec!["engine", "status", "--config"],
        vec!["engine", "status", "--other"],
    ] {
        assert_eq!(w.run_args(&args).status.code(), Some(2));
    }
    let help = w.run_args(&["--help"]);
    assert_eq!(help.status.code(), Some(0));
    assert!(
        String::from_utf8(help.stdout)
            .unwrap()
            .contains("wo engine status --config FILE [--json]")
    );
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, (bool, u64, SystemTime)> {
    fn visit(root: &Path, path: &Path, out: &mut BTreeMap<PathBuf, (bool, u64, SystemTime)>) {
        let m = fs::symlink_metadata(path).unwrap();
        out.insert(
            path.strip_prefix(root).unwrap().to_path_buf(),
            (m.is_dir(), m.len(), m.modified().unwrap()),
        );
        if m.is_dir() {
            for e in fs::read_dir(path).unwrap() {
                visit(root, &e.unwrap().path(), out);
            }
        }
    }
    let mut out = BTreeMap::new();
    visit(root, root, &mut out);
    out
}
#[test]
fn engine_status_changes_nothing() {
    let w = World::new();
    w.order(
        "1",
        "Work order 1: read",
        "## What follows\n- **Engine update:** needed.\n",
    );
    w.publish();
    let refs = || ["origin.git", "clone"].map(|dir| w.git(dir, &["for-each-ref"]));
    let indexes = || ["origin.git/index", "clone/.git/index"].map(|p| fs::read(w.p(p)).ok());
    let before_refs = refs();
    let before_indexes = indexes();
    let before = snapshot(&w.root);
    w.read(false, 100);
    w.data(100);
    assert_eq!(
        before,
        snapshot(&w.root),
        "file and directory paths, lengths and modification times"
    );
    assert_eq!(before_refs, refs());
    assert_eq!(before_indexes, indexes());
}

#[test]
fn engine_status_prints_no_absolute_path() {
    let w = World::new();
    w.order(
        "1",
        "Work order 1: good",
        "## What follows\n- **Engine update:** needed.\n",
    );
    w.publish();
    for broken in [false, true] {
        if broken {
            // A path-shaped ID exercises the shared subject parser and path protection.
            w.commit(&format!(
                "Work order 2({}): missing",
                w.p("private").display()
            ));
            w.publish();
            fs::remove_file(w.p("pin.json")).unwrap();
        }
        for json in [false, true] {
            let o = w.run(json);
            assert_eq!(o.status.code(), Some(if broken { 1 } else { 100 }));
            for bytes in [&o.stdout, &o.stderr] {
                assert!(!String::from_utf8_lossy(bytes).contains(w.root.to_str().unwrap()));
            }
        }
    }
    // A readable pin lets the malformed merge be examined too.
    let base = w.git("clone", &["rev-list", "--max-parents=0", "HEAD"]);
    w.pin(&base);
    for json in [false, true] {
        let s = w.read(json, 1);
        assert!(!s.contains(w.root.to_str().unwrap()));
        assert!(s.contains("could not read"));
    }
}
