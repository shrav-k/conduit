//! Status reads only repositories and coordinator files made by these tests.
#![cfg(unix)]
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs::{self, File};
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
            "wo-status-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let w = Self {
            root: root.canonicalize().unwrap(),
        };
        for d in ["home", "worktrees", "state", "turns", "drafts", "cache"] {
            fs::create_dir(w.p(d)).unwrap();
        }
        w.git(
            "",
            &["init", "--quiet", "--bare", "-b", "main", "origin.git"],
        );
        w.git("", &["clone", "--quiet", "origin.git", "clone"]);
        w.write("clone/.gitignore", "target/\n");
        w.write("clone/file", "base\n");
        w.commit("initial");
        w.publish();
        w.write("state/queue.jsonl", "");
        w.write("state/ledger.jsonl", "");
        w.config(
            json!({"turns":w.p("turns"), "drafts":w.p("drafts"), "gate_caches":[w.p("cache")]}),
        );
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
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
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
    fn config(&self, status: Value) {
        let mut c = json!({"clone":self.p("clone"), "worktrees":self.p("worktrees"), "state":self.p("state"), "messages":self.p("messages"), "remote":"origin", "base":"main", "identity":{"name":"Example","email":"example@example.invalid"}, "python":["unused"], "gate":{"argv":["unused"],"env":{}}, "gh":["unused"], "pr_footer":"", "trailers":["Example:"], "legacy_lock":self.p("legacy")});
        if !status.is_null() {
            c["status"] = status;
        }
        self.write("config.json", &c.to_string());
    }
    fn run(&self, json: bool) -> Output {
        let mut c = self.command(env!("CARGO_BIN_EXE_wo"));
        c.args(["status", "--config"]).arg(self.p("config.json"));
        if json {
            c.arg("--json");
        }
        c.output().unwrap()
    }
    #[track_caller]
    fn read(&self, json: bool, code: i32) -> String {
        let o = self.run(json);
        assert_eq!(o.status.code(), Some(code), "status exit");
        assert!(o.stderr.is_empty(), "status stderr must be empty");
        String::from_utf8(o.stdout).unwrap()
    }
    fn data(&self) -> Value {
        serde_json::from_str(&self.read(true, 0)).unwrap()
    }
    fn tree(&self, name: &str, branch: &str) {
        self.git(
            "clone",
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                branch,
                self.p(&format!("worktrees/{name}")).to_str().unwrap(),
                "origin/main",
            ],
        );
    }
    fn record(&self, tree: &str, name: &str, head: &str, started: &str, finished: Option<&str>) {
        self.write(&format!("worktrees/{tree}/target/gate/{name}.json"), &json!({"head":head,"started":started,"finished":finished,"result":if finished.is_some(){"passed"}else{"incomplete"},"private_extra":"must never print"}).to_string());
    }
}

#[test]
fn status_reads_main_and_merged_orders() {
    let w = World::new();
    let mut commits = Vec::new();
    for s in [
        "Work order 7: a (#1)",
        "Work order 8b: b (#2)",
        "Work order 9, second half: c (#3)",
        "Decision 4 done",
    ] {
        commits.push(w.commit(s));
    }
    w.publish();
    let head = w.git("clone", &["rev-parse", "origin/main"]);
    let tree = w.git("clone", &["rev-parse", "HEAD^{tree}"]);
    let new = w.git(
        "origin.git",
        &["commit-tree", &tree, "-p", &head, "-m", "unfetched"],
    );
    w.git("origin.git", &["update-ref", "refs/heads/main", &new]);
    let fetched = a78_coordinator::time::format_utc(
        fs::metadata(w.p("clone/.git/FETCH_HEAD"))
            .unwrap()
            .modified()
            .unwrap(),
    );
    let d = w.data();
    assert_eq!(d["main"]["commit"], head);
    assert_eq!(d["main"]["fetched"], fetched);
    let entries = d["merged"]["entries"].as_array().unwrap();
    assert_eq!(
        entries
            .iter()
            .map(|v| v["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["9", "8b", "7"]
    );
    assert_eq!(
        entries
            .iter()
            .map(|v| v["pr"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        [3, 2, 1]
    );
    let s = w.read(false, 0);
    assert!(s.contains(&head) && s.contains(&fetched) && !s.contains(&new));
    let lines: Vec<_> = s
        .lines()
        .filter(|line| line.starts_with("merged:"))
        .collect();
    assert_eq!(
        lines,
        vec![
            "merged: 3 orders".to_string(),
            format!("merged: 9 {} (#3)", commits[2]),
            format!("merged: 8b {} (#2)", commits[1]),
            format!("merged: 7 {} (#1)", commits[0])
        ],
        "person's merged lines and order"
    );
    assert!(!s.lines().any(|line| line.starts_with("merged: 4 ")));
}

#[test]
fn status_reports_worktrees_and_whether_each_merged() {
    let w = World::new();
    w.commit("Work order 7: a (#1)");
    w.publish();
    w.tree("a", "wo/7-x");
    w.tree("b", "wo/10-y");
    w.tree("c", "wo/11-z");
    w.tree("d", "wo/order-z");
    w.write("worktrees/b/file", "changed\n");
    w.write("worktrees/b/untracked", "new\n");
    w.git(
        "clone",
        &[
            "worktree",
            "add",
            "--quiet",
            "--detach",
            w.p("worktrees/e").to_str().unwrap(),
            "origin/main",
        ],
    );
    w.git(
        "clone",
        &[
            "worktree",
            "add",
            "--quiet",
            "--detach",
            w.p("outside-private").to_str().unwrap(),
            "origin/main",
        ],
    );
    fs::create_dir(w.p("worktrees/plain")).unwrap();
    // A real conflicting rebase, left stopped.
    w.write("worktrees/c/file", "branch\n");
    w.git("worktrees/c", &["add", "file"]);
    w.git("worktrees/c", &["commit", "--quiet", "-m", "branch"]);
    w.write("clone/file", "upstream\n");
    w.commit("upstream");
    let o = w
        .command("git")
        .args(a78_coordinator::git::FIXED)
        .args(["rebase", "main"])
        .current_dir(w.p("worktrees/c"))
        .output()
        .unwrap();
    assert!(!o.status.success());
    let d = w.data();
    let a = d["worktrees"]["entries"].as_array().unwrap();
    assert_eq!(a.len(), 5);
    assert_eq!(d["worktrees"]["others"], 2);
    assert_eq!(a[0]["merge"]["id"], "7");
    assert_eq!(a[1]["changed"], 2);
    assert!(a[1]["merge"].is_null());
    assert!(
        a[2]["operations"]
            .as_array()
            .unwrap()
            .contains(&json!("rebase"))
    );
    assert_eq!(a[4]["branch"], "detached");
    assert_eq!(d["branches"]["count"], 4);
    assert_eq!(d["branches"]["merged"], 1);
    let s = w.read(false, 0);
    for part in [
        "worktree a:",
        "merged as",
        "(#1)",
        "2 changed paths",
        "rebase",
        "no merge names 10",
        "no order ID",
        "detached",
        "worktrees: 2 others",
    ] {
        assert!(s.contains(part), "missing {part}");
    }
    assert!(!s.contains("outside-private") && !s.contains("plain"));
}

#[test]
fn status_reports_the_queue_and_its_locks() {
    let w = World::new();
    w.tree("a", "wo/7-x");
    w.tree("b", "wo/10-y");
    let head = w.git("clone", &["rev-parse", "HEAD"]);
    let q=[("a","wo/7-x"),("b","wo/10-y")].map(|(name,branch)|json!({"name":name,"branch":branch,"onto":null,"after":[],"added":"2026-01-01T00:00:00Z"}).to_string()+"\n").concat();
    w.write("state/queue.jsonl", &q);
    let l=[("a","end","merged"),("b","rebase","ok")].map(|(name,step,outcome)|json!({"name":name,"attempt":1,"step":step,"outcome":outcome,"started":"t","ended":"t","why":"", "pr":1,"commit":head}).to_string()+"\n").concat();
    w.write("state/ledger.jsonl", &l);
    w.write("legacy/owner", "fixture owner\nignored second line\n");
    let o = w
        .command(env!("CARGO_BIN_EXE_wo"))
        .args(["queue", "status", "--config"])
        .arg(w.p("config.json"))
        .output()
        .unwrap();
    assert!(o.status.success());
    let expected = String::from_utf8(o.stdout).unwrap();
    let d = w.data();
    assert_eq!(
        d["queue"]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned() + "\n")
            .collect::<String>(),
        expected
    );
    let s = w.read(false, 0);
    for line in expected.lines() {
        assert!(s.contains(&format!("queue: {line}\n")));
    }
    assert!(s.contains("state=stopped") && s.contains("legacy-lock: held fixture owner"));
    let lock = File::create(w.p("state/queue.lock")).unwrap();
    lock.lock().unwrap();
    assert_eq!(w.data()["queue"]["held"], true);
    drop(lock);
    fs::remove_file(w.p("legacy/owner")).unwrap();
    assert!(
        w.read(false, 0)
            .contains("legacy-lock: held, no owner line")
    );
    let d = w.data();
    assert_eq!(d["legacy_lock"]["held"], true);
    assert!(d["legacy_lock"]["owner"].is_null());
    fs::create_dir(w.p("legacy/owner")).unwrap();
    assert!(w.read(false, 1).contains("legacy-lock: could not read:"));
    fs::remove_dir_all(w.p("legacy")).unwrap();
    assert!(w.read(false, 0).contains("legacy-lock: free"));
}

#[test]
fn status_reports_gate_locks_and_records() {
    let w = World::new();
    let mut child = w
        .command("git")
        .arg("--version")
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let dead = child.id();
    child.wait().unwrap();
    for (dir, pid) in [("cache", std::process::id()), ("dead", dead)] {
        w.write(&format!("{dir}/gate.lock"),&json!({"pid":pid,"head":"a".repeat(40),"started":"2026-01-01T00:00:00Z","private":"do not print"}).to_string());
    }
    fs::create_dir(w.p("free")).unwrap();
    w.write("bad/gate.lock", "not JSON");
    w.config(json!({"gate_caches":[w.p("cache"),w.p("dead"),w.p("free"),w.p("bad")]}));
    w.tree("a", "wo/1-x");
    w.tree("b", "wo/2-x");
    let head = w.git("clone", &["rev-parse", "HEAD"]);
    w.record(
        "a",
        "match",
        &head,
        "2026-01-02T00:00:00Z",
        Some("2026-01-02T01:00:00Z"),
    );
    w.record("a", "older", &"b".repeat(40), "2026-01-01T00:00:00Z", None);
    w.record(
        "b",
        "incomplete",
        &"c".repeat(40),
        "2026-01-03T00:00:00Z",
        None,
    );
    w.record(
        "a",
        "newer-unrelated",
        &"d".repeat(40),
        "2026-01-04T00:00:00Z",
        None,
    );
    let d: Value = serde_json::from_str(&w.read(true, 1)).unwrap();
    let caches = &d["gate_caches"]["entries"];
    assert_eq!(caches[0]["source"], "status.gate_caches[1]");
    assert_eq!(caches[1]["source"], "status.gate_caches[2]");
    assert_eq!(caches[0]["running"], true);
    assert_eq!(caches[1]["running"], false);
    assert_eq!(caches[2]["held"], false);
    assert_eq!(caches[3]["read"], false);
    assert_eq!(d["worktrees"]["entries"][0]["gate"]["head"], head[..12]);
    assert_eq!(d["worktrees"]["entries"][1]["gate"]["result"], "incomplete");
    let s = w.read(false, 1);
    for p in [
        "gate-cache 1: held",
        "gate-cache 2: held",
        "not running",
        "gate-cache 3: free",
        "gate-cache 4: could not read",
        "incomplete",
    ] {
        assert!(s.contains(p), "missing {p}");
    }
    assert!(!s.contains("do not print") && !s.contains("private_extra"));
}

#[test]
fn status_reports_running_and_ended_turns() {
    let w = World::new();
    w.write("turns/live-done.txt", "start 01:02:03\n");
    w.write("turns/ok-done.txt", "start 01:02:03\nok exit 0\n");
    w.write("turns/fail-done.txt", "start 01:02:03\nfail exit 1\n");
    w.write("turns/unknown-args.json", "arguments never read");
    let d = w.data();
    assert_eq!(d["turns"]["without_done"], 1);
    let entries = d["turns"]["entries"].as_array().unwrap();
    assert!(
        entries
            .iter()
            .any(|v| v["name"] == "live" && v["state"] == "running" && v["start"] == "01:02:03")
    );
    assert!(
        entries
            .iter()
            .any(|v| v["name"] == "fail" && v["exit"] == 1)
    );
    let s = w.read(false, 0);
    for p in [
        "turn live: running",
        "01:02:03",
        "turn ok: ended exit 0",
        "turn fail: ended exit 1",
        "turns: 1 without a done file",
    ] {
        assert!(s.contains(p), "missing {p}");
    }
    for n in 0..7 {
        w.write(
            &format!("turns/ended{n}-done.txt"),
            &format!("start 01:02:03\nended{n} exit 0\n"),
        );
    }
    assert_eq!(
        w.read(false, 0)
            .lines()
            .filter(|l| l.starts_with("turn ") && l.contains(": ended"))
            .count(),
        5
    );
    assert_eq!(w.data()["turns"]["entries"].as_array().unwrap().len(), 10);
}

#[test]
fn status_reports_drafts_not_on_main() {
    let w = World::new();
    w.write("clone/docs/work-orders/20-written.md", "order");
    w.commit("Work order 21: merged (#4)");
    w.publish();
    for p in [
        "drafts/set/20-a.md",
        "drafts/set/21-b.md",
        "drafts/set/22-c.md",
        "drafts/23-ignored.md",
    ] {
        w.write(p, "never read");
    }
    let d = w.data();
    let a = d["drafts"]["entries"].as_array().unwrap();
    assert_eq!(a.len(), 3);
    assert_eq!(a[0]["on_main"], true);
    assert_eq!(a[1]["on_main"], true);
    assert_eq!(a[2]["on_main"], false);
    let s = w.read(false, 0);
    assert!(s.contains("draft 22: not on main") && s.contains("drafts: 2 on main"));
    assert!(!s.contains("draft 20:") && !s.contains("draft 23:"));
}

#[test]
fn status_says_could_not_read() {
    journal_vanishing_mid_read_is_could_not_read();
    let mut missed = Vec::new();
    for journal in ["queue.jsonl", "ledger.jsonl"] {
        let missing = World::new();
        let head = missing.git("clone", &["rev-parse", "HEAD"]);
        missing.write(
            "state/queue.jsonl",
            &(json!({"name":"merged","branch":"main","onto":null,"after":[],"added":"t"})
                .to_string()
                + "\n"),
        );
        missing.write("state/ledger.jsonl", &(json!({"name":"merged","attempt":1,"step":"end","outcome":"merged","started":"t","ended":"t","why":"","pr":1,"commit":head}).to_string()+"\n"));
        fs::remove_file(missing.p(&format!("state/{journal}"))).unwrap();
        for json in [false, true] {
            let o = missing.run(json);
            let text = String::from_utf8(o.stdout).unwrap();
            let unreadable = if json {
                let d: Value = serde_json::from_str(&text).unwrap();
                d["queue"]["read"] == false
                    && d["queue"]["why"].as_str().unwrap_or("").contains("state")
            } else {
                text.contains("queue: could not read: state")
            };
            if o.status.code() != Some(1) || !unreadable {
                missed.push(format!("{journal} json={json}"));
            }
        }
    }
    assert!(
        missed.is_empty(),
        "missing journals incorrectly read: {}",
        missed.join(", ")
    );

    partial_reads_keep_facts();
    let w = World::new();
    fs::remove_dir_all(w.p("state")).unwrap();
    fs::remove_dir(w.p("turns")).unwrap();
    fs::remove_dir(w.p("cache")).unwrap();
    w.tree("a", "wo/1-x");
    w.write("worktrees/a/target/gate/bad.json", "bad");
    let s = w.read(false, 1);
    for p in [
        "queue: could not read: state",
        "turns: could not read: status.turns",
        "gate-cache 1: could not read: status.gate_caches[1]",
        "worktree a: gate could not read:",
        "main:",
    ] {
        assert!(s.contains(p), "missing {p}");
    }
    let d: Value = serde_json::from_str(&w.read(true, 1)).unwrap();
    assert_eq!(d["queue"]["read"], false);
    let other = World::new();
    other.config(Value::Null);
    let d = other.data();
    for k in ["turns", "drafts", "gate_caches"] {
        assert_eq!(d[k]["read"], "not configured");
    }
    assert!(other.read(false, 0).contains("turns: not configured"));
    fs::remove_file(other.p("clone/.git/FETCH_HEAD")).unwrap();
    assert!(
        other
            .read(false, 1)
            .contains("last fetched: could not read")
    );
    for invalid in [
        json!({"unknown":true}),
        json!({"turns":"relative"}),
        json!({"drafts":false}),
        json!({"gate_caches":["relative"]}),
        json!([]),
    ] {
        other.config(invalid);
        let o = other.run(true);
        assert_eq!(o.status.code(), Some(2));
        assert!(o.stdout.is_empty());
        assert!(
            !String::from_utf8(o.stderr)
                .unwrap()
                .contains(other.root.to_str().unwrap())
        );
    }
}

/// The ledger disappears while `wo status` reads the queue, held open here as a FIFO: the
/// ledger's own read must fail, not read as empty. Opening the FIFO for writing returns only once
/// `wo status` has opened it for reading, so no sleep orders the steps.
fn journal_vanishing_mid_read_is_could_not_read() {
    use std::io::Write;
    use std::sync::mpsc;
    let mut missed = Vec::new();
    for json in [false, true] {
        let w = World::new();
        let head = w.git("clone", &["rev-parse", "HEAD"]);
        w.write("state/ledger.jsonl", &(json!({"name":"merged","attempt":1,"step":"end","outcome":"merged","started":"t","ended":"t","why":"","pr":1,"commit":head}).to_string()+"\n"));
        let queue = w.p("state/queue.jsonl");
        fs::remove_file(&queue).unwrap();
        let made = w.command("mkfifo").arg(&queue).status().unwrap();
        assert!(made.success(), "mkfifo failed");
        let mut c = w.command(env!("CARGO_BIN_EXE_wo"));
        c.args(["status", "--config"]).arg(w.p("config.json"));
        if json {
            c.arg("--json");
        }
        let mut child = c
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (sent, opened) = mpsc::channel();
        let path = queue.clone();
        std::thread::spawn(move || {
            let _ = sent.send(fs::OpenOptions::new().write(true).open(path));
        });
        let mut fifo = match opened.recv_timeout(std::time::Duration::from_secs(120)) {
            Ok(fifo) => fifo.unwrap(),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = File::open(&queue);
                panic!("wo status never opened queue.jsonl");
            }
        };
        fs::remove_file(w.p("state/ledger.jsonl")).unwrap();
        fifo.write_all(
            (json!({"name":"merged","branch":"main","onto":null,"after":[],"added":"t"})
                .to_string()
                + "\n")
                .as_bytes(),
        )
        .unwrap();
        drop(fifo);
        let o = child.wait_with_output().unwrap();
        let text = String::from_utf8(o.stdout).unwrap();
        let unreadable = if json {
            let d: Value = serde_json::from_str(&text).unwrap();
            d["queue"]["read"] == false
                && d["queue"]["why"].as_str().unwrap_or("").contains("state")
        } else {
            text.contains("queue: could not read: state")
        };
        let root = w.root.to_str().unwrap();
        let leaked = text.contains(root) || String::from_utf8_lossy(&o.stderr).contains(root);
        if o.status.code() != Some(1) || !unreadable || leaked {
            missed.push(format!("json={json}"));
        }
    }
    assert!(
        missed.is_empty(),
        "a journal that vanished mid-read was read: {}",
        missed.join(", ")
    );
}

fn partial_reads_keep_facts() {
    let mut lost = Vec::new();
    let gate = World::new();
    gate.tree("a", "wo/1-x");
    gate.write("worktrees/a/file", "changed\n");
    gate.write("worktrees/a/target/gate/bad.json", "bad");
    let head = gate.git("clone", &["rev-parse", "HEAD"]);
    let d: Value = serde_json::from_str(&gate.read(true, 1)).unwrap();
    let e = &d["worktrees"]["entries"][0];
    if e["branch"] != "wo/1-x"
        || e["head"] != head[..12]
        || e["changed"] != 1
        || e["operations"] != json!([])
        || e["gate"]["record"] != "could not read"
        || e["read"] != false
    {
        lost.push("malformed gate hid worktree facts");
    }
    let text = gate.read(false, 1);
    if !text.contains(&format!(
        "worktree a: wo/1-x {} 1 changed paths",
        &head[..12]
    )) || !text.contains("worktree a: gate could not read:")
    {
        lost.push("malformed gate hid person's git line");
    }

    let fetch = World::new();
    let head = fetch.git("clone", &["rev-parse", "HEAD"]);
    fs::remove_file(fetch.p("clone/.git/FETCH_HEAD")).unwrap();
    let d: Value = serde_json::from_str(&fetch.read(true, 1)).unwrap();
    if d["main"]["commit"] != head
        || d["main"]["fetched"] != "could not read"
        || d["main"]["read"] != false
    {
        lost.push("missing fetch time hid main commit");
    }
    if !fetch
        .read(false, 1)
        .contains(&format!("main: {head} last fetched: could not read"))
    {
        lost.push("missing fetch time hid person's commit");
    }

    // Remove only an ancestor object: log fails, while HEAD, its tree and worktree reads work.
    let history = World::new();
    let parent = history.git("clone", &["rev-parse", "HEAD"]);
    history.write("clone/docs/work-orders/20-written.md", "order");
    let head = history.commit("Work order 1: merged (#1)");
    history.publish();
    history.tree("a", "wo/1-x");
    history.write("drafts/set/20-a.md", "never read");
    history.write("drafts/set/21-b.md", "never read");
    fs::remove_file(history.p(&format!(
        "clone/.git/objects/{}/{}",
        &parent[..2],
        &parent[2..]
    )))
    .unwrap();
    let d: Value = serde_json::from_str(&history.read(true, 1)).unwrap();
    assert_eq!(d["merged"]["read"], false, "fixture must fail git log");
    let e = &d["worktrees"]["entries"][0];
    if e["branch"] != "wo/1-x"
        || e["head"] != head[..12]
        || e["merge"] != "could not read"
        || e["gate"]["record"] != false
    {
        lost.push("failed history hid worktree facts");
    }
    if d["branches"]["count"] != 1 || d["branches"]["merged"] != "could not read" {
        lost.push("failed history hid branch count");
    }
    if d["drafts"]["entries"][0]["on_main"] != true
        || d["drafts"]["entries"][1]["id"] != "21"
        || d["drafts"]["entries"][1]["on_main"] != "could not read"
    {
        lost.push("failed history hid draft facts");
    }
    let text = history.read(false, 1);
    if !text.contains(&format!(
        "worktree a: wo/1-x {} clean; merge could not read:",
        &head[..12]
    )) || !text.contains("branches: 1 wo/ branches, merged could not read:")
        || !text.contains("draft 21: could not read:")
        || !text.contains("drafts: 1 on main")
    {
        lost.push("failed history hid person's facts");
    }
    assert!(
        lost.is_empty(),
        "partial reads lost facts: {}",
        lost.join(", ")
    );
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, (u64, SystemTime, Option<Vec<u8>>)> {
    fn visit(
        root: &Path,
        p: &Path,
        out: &mut BTreeMap<PathBuf, (u64, SystemTime, Option<Vec<u8>>)>,
    ) {
        let m = fs::symlink_metadata(p).unwrap();
        out.insert(
            p.strip_prefix(root).unwrap().into(),
            (
                m.len(),
                m.modified().unwrap(),
                if m.is_file() {
                    Some(fs::read(p).unwrap())
                } else {
                    None
                },
            ),
        );
        if m.is_dir() {
            for e in fs::read_dir(p).unwrap() {
                visit(root, &e.unwrap().path(), out);
            }
        }
    }
    let mut out = BTreeMap::new();
    visit(root, root, &mut out);
    out
}
#[test]
fn status_changes_nothing() {
    let w = World::new();
    w.tree("a", "wo/1-x");
    w.write("worktrees/a/untracked", "new");
    w.write("turns/live-done.txt", "start 01:02:03\n");
    w.write("state/queue.lock", "");
    w.write("legacy/owner", "fixture owner\n");
    // Same tracked bytes, deliberately stale stat data: ordinary status refreshes the index.
    let tracked = w.p("worktrees/a/file");
    let old_time = fs::metadata(&tracked).unwrap().modified().unwrap();
    let bytes = fs::read(&tracked).unwrap();
    fs::write(&tracked, bytes).unwrap();
    File::options()
        .write(true)
        .open(&tracked)
        .unwrap()
        .set_modified(old_time + std::time::Duration::from_secs(5))
        .unwrap();
    let refs = ["clone", "origin.git", "worktrees/a"].map(|p| w.git(p, &["for-each-ref"]));
    let before = snapshot(&w.root);
    w.read(false, 0);
    w.read(true, 0);
    let after = snapshot(&w.root);
    assert!(
        before == after,
        "status changed a path, length, mtime or file bytes (including indexes)"
    );
    assert_eq!(
        refs,
        ["clone", "origin.git", "worktrees/a"].map(|p| w.git(p, &["for-each-ref"]))
    );
}

#[test]
fn status_prints_no_absolute_path() {
    let embedded = World::new();
    let private_path = embedded.p("not-configured").display().to_string();
    let mut leaks = Vec::new();
    embedded.write(
        "config.json",
        &json!({format!("path({private_path})"):true}).to_string(),
    );
    for json in [false, true] {
        let o = embedded.run(json);
        assert_eq!(o.status.code(), Some(2));
        if String::from_utf8(o.stderr).unwrap().contains(&private_path) {
            leaks.push(format!("rejected key json={json}"));
        }
    }
    embedded.config(Value::Null);
    embedded.write("legacy/owner", &format!("owner({private_path})\n"));
    for json in [false, true] {
        let text = embedded.read(json, 0);
        if text.contains(&private_path) {
            leaks.push(format!("owner punctuation json={json}"));
        }
    }
    assert!(
        leaks.is_empty(),
        "embedded absolute path escaped: {}",
        leaks.join(", ")
    );
    // Configured paths must become their keys before generic redaction, in errors too.
    embedded.write("state/queue.jsonl", "invalid JSON\n");
    let d: Value = serde_json::from_str(&embedded.read(true, 1)).unwrap();
    let why = d["queue"]["why"].as_str().unwrap();
    assert!(why.contains("state.queue.jsonl") && !why.contains("<path>"));
    embedded.write("state/queue.jsonl", "");
    embedded.config(json!({"gate_caches":[embedded.p("cache")]}));
    embedded.write(
        "legacy/owner",
        &format!("owner({})\n", embedded.p("cache/gate.lock").display()),
    );
    for json in [false, true] {
        let text = embedded.read(json, 0);
        assert!(text.contains("status.gate_caches[1]"));
        assert!(!text.contains(embedded.root.to_str().unwrap()));
    }

    let w = World::new();
    w.tree("a", "wo/1-x");
    w.write(
        "legacy/owner",
        &format!(
            "wo queue pid 1 lock {}\n",
            w.p("state/queue.lock").display()
        ),
    );
    for missing in [false, true] {
        if missing {
            fs::remove_dir_all(w.p("state")).unwrap();
            fs::remove_dir(w.p("turns")).unwrap();
        }
        for json in [false, true] {
            let o = w.run(json);
            assert_eq!(
                o.status.code(),
                Some(if missing { 1 } else { 0 }),
                "status exit"
            );
            for b in [o.stdout, o.stderr] {
                assert!(
                    !String::from_utf8(b)
                        .unwrap()
                        .contains(w.root.to_str().unwrap()),
                    "absolute path escaped"
                );
            }
        }
    }
}
