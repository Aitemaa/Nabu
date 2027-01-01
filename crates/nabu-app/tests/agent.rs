use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};
use tempfile::TempDir;

const SHARES: &str = if cfg!(windows) {
    "Roaming/nabu/shares.json"
} else {
    ".config/nabu/shares.json"
};

struct Home(TempDir);

impl Home {
    /// A home folder with some files in `in`, which is shared with this level.
    fn new(level: &str) -> Self {
        let home = Self(tempfile::tempdir().unwrap());
        for (path, text) in [
            ("in/a.txt", "one\ntwo needles\n"),
            ("in/b.txt", "b"),
            ("in/sub/copy of b.txt", "b"),
            ("in/.env", "KEY=1"),
            ("in/server.pem", "key"),
            ("out/private.txt", "needles"),
        ] {
            fs::create_dir_all(home.at(path).parent().unwrap()).unwrap();
            fs::write(home.at(path), text).unwrap();
        }
        let (code, out) = home.nabu(&["share", "in", "--level", level]);
        assert_eq!(code, 0, "{out}");
        home
    }

    fn at(&self, path: &str) -> PathBuf {
        let root = nabu_engine::real_folder(self.0.path()).unwrap();
        root.join(path).components().collect()
    }

    fn there(&self, path: &str) -> bool {
        self.at(path).symlink_metadata().is_ok()
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(self.0.path())
            .env("HOME", self.0.path())
            .env("USERPROFILE", self.0.path())
            .env("APPDATA", self.at("Roaming"))
            .env("LOCALAPPDATA", self.at("Local"))
            .env_remove("XDG_STATE_HOME")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME");
        command
    }

    fn nabu(&self, args: &[&str]) -> (i32, String) {
        let mut command = self.command(env!("CARGO_BIN_EXE_nabu"));
        let out = command.args(args).stdin(Stdio::null()).output().unwrap();
        let text = [out.stdout, out.stderr].concat();
        (out.status.code().unwrap(), String::from_utf8(text).unwrap())
    }

    /// Runs a tool through `--tool`.
    fn tool(&self, name: &str, input: Value) -> Result<Value, String> {
        let (code, out) = self.nabu(&["--tool", name, &input.to_string()]);
        match code {
            0 => Ok(serde_json::from_str(&out).unwrap()),
            _ => Err(out),
        }
    }

    fn mv(&self, from: &str, to: &str) -> Value {
        json!({"op": "move", "from": self.at(from), "to": self.at(to)})
    }

    fn plan(&self, ops: &[Value]) -> Value {
        json!({"title": "Tidy up", "ops": ops})
    }
}

struct Client {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    modern: bool,
    id: u64,
}

impl Client {
    fn start(home: &Home) -> Self {
        let mut child = home
            .command(env!("CARGO_BIN_EXE_nabu"))
            .arg("--mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            input: child.stdin.take(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
            modern: false,
            id: 0,
        }
    }

    fn with_handshake(home: &Home, capabilities: Value) -> Self {
        let mut client = Self::start(home);
        let hello = client.request(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": capabilities,
                "clientInfo": {"name": "tester", "version": "1"},
            }),
        );
        assert_eq!(hello["result"]["protocolVersion"], "2025-11-25");
        client.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        client
    }

    fn send(&mut self, message: Value) {
        writeln!(self.input.as_mut().unwrap(), "{message}").unwrap();
    }

    fn next(&mut self) -> Value {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    fn start_request(&mut self, method: &str, mut params: Value) -> u64 {
        self.id += 1;
        if self.modern {
            params["_meta"] = json!({
                "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientCapabilities": {"elicitation": {"form": {}}},
                "io.modelcontextprotocol/clientInfo": {"name": "tester", "version": "1"},
            });
        }
        let id = self.id;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        id
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.start_request(method, params);
        let answer = self.next();
        assert_eq!(answer["id"], id, "{answer}");
        answer
    }

    fn start_tool(&mut self, name: &str, input: Value) -> u64 {
        self.start_request("tools/call", json!({"name": name, "arguments": input}))
    }

    fn tool(&mut self, name: &str, input: Value) -> Value {
        let answer = self.request("tools/call", json!({"name": name, "arguments": input}));
        data(&answer)
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        drop(self.input.take());
        let status = self.child.wait().unwrap();
        if !std::thread::panicking() {
            assert!(status.success());
        }
    }
}

fn data(answer: &Value) -> Value {
    let result = &answer["result"];
    assert_eq!(result["isError"], false, "{answer}");
    serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[test]
fn changes_wait_for_the_user() {
    let home = Home::new("ask");
    let mut client = Client::with_handshake(&home, json!({"elicitation": {}}));
    let tools = client.request("tools/list", json!({}));
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 9);

    let plan = home.plan(&[home.mv("in/a.txt", "in/texts/a.txt")]);
    let call = client.start_tool("propose_changes", plan.clone());
    let question = client.next();
    assert_eq!(question["method"], "elicitation/create");
    let text = question["params"]["message"].as_str().unwrap();
    assert!(
        text.replace('\\', "/")
            .starts_with("move 1, create 1 folder in ~/in\n")
            && text.contains("Tidy up")
    );
    assert!(home.there("in/a.txt"));

    // Other calls do not have to wait for the answer.
    let list = client.tool("list", json!({"path": home.at("in")}));
    assert_eq!(list["total"], 3);
    assert_eq!(list["hidden_or_secret"], 2);

    client.send(json!({"jsonrpc": "2.0", "id": question["id"], "result": {"action": "accept"}}));
    let answer = client.next();
    assert_eq!(answer["id"], call);
    assert_eq!(data(&answer)["status"], "applied");
    assert!(home.there("in/texts/a.txt") && !home.there("in/a.txt"));
    assert!(home.nabu(&["history"]).1.contains("agent tester"));

    client.start_tool("undo", json!({}));
    let question = client.next();
    client.send(json!({"jsonrpc": "2.0", "id": question["id"], "result": {"action": "decline"}}));
    assert_eq!(data(&client.next())["status"], "declined");
    assert!(home.there("in/texts/a.txt"));

    client.start_tool("undo", json!({}));
    let question = client.next();
    client.send(json!({"jsonrpc": "2.0", "id": question["id"], "result": {"action": "accept"}}));
    assert_eq!(data(&client.next())["status"], "undone");
    assert!(home.there("in/a.txt") && !home.there("in/texts"));

    // An answer counts once, and a cancelled call is declined.
    client.send(json!({"jsonrpc": "2.0", "id": question["id"], "result": {"action": "accept"}}));
    let call = client.start_tool("propose_changes", plan);
    client.next();
    let cancel = json!({"requestId": call, "reason": "stop"});
    client.send(json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": cancel}));
    assert_eq!(client.request("ping", json!({}))["result"], json!({}));
    assert_eq!(home.nabu(&["approve"]).0, 2);
    assert!(home.there("in/a.txt"));
}

#[test]
fn the_revision_without_a_handshake() {
    let home = Home::new("ask");
    let mut client = Client::start(&home);
    client.modern = true;
    let about = client.request("server/discover", json!({}));
    assert_eq!(about["result"]["supportedVersions"], json!(["2026-07-28"]));
    assert_eq!(about["result"]["resultType"], "complete");

    let plan = home.plan(&[home.mv("in/a.txt", "in/c.txt")]);
    let call = json!({"name": "propose_changes", "arguments": plan});
    let first = client.request("tools/call", call.clone())["result"].take();
    assert_eq!(first["resultType"], "input_required");
    let ask = &first["inputRequests"]["approval"];
    assert_eq!(ask["method"], "elicitation/create");

    let mut again = call.clone();
    again["requestState"] = first["requestState"].clone();
    let repeated = client.request("tools/call", again.clone());
    assert_eq!(repeated["result"]["resultType"], "input_required");

    // An approval does not carry over to another plan.
    let mut other = again.clone();
    other["inputResponses"] = json!({"approval": {"action": "accept"}});
    other["arguments"] = home.plan(&[home.mv("in/b.txt", "in/c.txt")]);
    let other = client.request("tools/call", other);
    assert_eq!(other["result"]["resultType"], "input_required");
    assert!(home.there("in/a.txt") && home.there("in/b.txt"));

    again["inputResponses"] = json!({"approval": {"action": "accept"}});
    let done = client.request("tools/call", again);
    assert_eq!(done["result"]["resultType"], "complete");
    assert_eq!(data(&done)["status"], "applied");
    assert!(home.there("in/c.txt"));

    client.modern = false;
    let key = "io.modelcontextprotocol/protocolVersion";
    let wrong = client.request("tools/list", json!({"_meta": {key: "2030-01-01"}}));
    assert_eq!(wrong["error"]["code"], -32022);
}

#[cfg(target_os = "linux")]
#[test]
fn approval_in_a_terminal() {
    let home = Home::new("ask");
    let mut client = Client::with_handshake(&home, json!({}));
    let propose = |client: &mut Client, from: &str, to: &str| {
        let plan = home.plan(&[home.mv(from, to)]);
        let waiting = client.tool("propose_changes", plan);
        assert_eq!(waiting["status"], "waiting");
        waiting["id"].as_str().unwrap().to_string()
    };
    let in_terminal = |id: &str, answer: &str| {
        let line = format!("{} approve {id}", env!("CARGO_BIN_EXE_nabu"));
        let mut child = home
            .command("script")
            .args(["-qec", &line, "/dev/null"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(child.stdin.as_mut().unwrap(), "{answer}").unwrap();
        String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
    };
    let status = |client: &mut Client, id: &str| {
        client.request(
            "tools/call",
            json!({"name": "check_proposal", "arguments": {"id": id}}),
        )
    };

    let id = propose(&mut client, "in/a.txt", "in/c.txt");
    let (code, out) = home.nabu(&["approve", &id]);
    assert!(code == 1 && out.contains("in a terminal"), "{out}");
    assert_eq!(data(&status(&mut client, &id))["status"], "waiting");
    let out = in_terminal(&id, "y");
    assert!(out.contains("1 change done"), "{out}");
    assert_eq!(data(&status(&mut client, &id))["status"], "applied");
    assert!(home.there("in/c.txt"));
    assert!(in_terminal(&id, "y").contains("already decided"));

    let id = propose(&mut client, "in/b.txt", "in/d.txt");
    in_terminal(&id, "n");
    assert_eq!(data(&status(&mut client, &id))["status"], "declined");

    // What the user sees is what happens, or nothing does.
    let id = propose(&mut client, "in/b.txt", "in/new/b.txt");
    fs::create_dir(home.at("in/new")).unwrap();
    let out = in_terminal(&id, "y");
    assert!(out.contains("changed since"), "{out}");
    assert_eq!(status(&mut client, &id)["result"]["isError"], true);

    let id = propose(&mut client, "in/b.txt", "in/e.txt");
    assert_eq!(home.nabu(&["unshare", "in"]).0, 0);
    assert!(in_terminal(&id, "y").contains("not in a shared folder"));
    assert!(home.there("in/b.txt"));
}

#[test]
fn nothing_outside_is_reachable() {
    let home = Home::new("auto");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(home.at("out"), home.at("in/way")).unwrap();
        std::os::unix::fs::symlink(home.at("out/private.txt"), home.at("in/file")).unwrap();
    }
    // A junction, which needs no special rights.
    #[cfg(windows)]
    {
        let mut link = Command::new("cmd");
        link.args(["/c", "mklink", "/J"])
            .arg(home.at("in/way"))
            .arg(home.at("out"));
        assert!(link.output().unwrap().status.success());
    }
    for path in [
        "out",
        "out/private.txt",
        "in/way",
        "in/way/private.txt",
        "in/file",
        "in/../out/private.txt",
        "in/.env",
        "in/server.pem",
        SHARES,
    ] {
        for tool in ["list", "read", "search", "disk_usage", "find_duplicates"] {
            let error = home.tool(tool, json!({"path": home.at(path)})).unwrap_err();
            assert!(!error.contains("KEY="), "{error}");
        }
    }
    let found = home.tool("search", json!({"path": home.at("in"), "text": "NEEDLES"}));
    let found = found.unwrap()["found"].take();
    assert_eq!(found.as_array().unwrap().len(), 1, "{found}");
    assert_eq!(
        found[0]["lines"][0],
        json!({"line": 2, "text": "two needles"})
    );

    let shares = fs::read(home.at(SHARES)).unwrap();
    for (from, to) in [
        ("in/a.txt", "out/a.txt"),
        ("in/a.txt", "in/way/a.txt"),
        ("out/private.txt", "in/p.txt"),
        ("in/way/private.txt", "in/p.txt"),
        ("in/.env", "in/env.txt"),
        ("in/a.txt", "in/.hidden"),
        ("in/a.txt", SHARES),
        ("in", "in/x"),
    ] {
        for op in ["move", "copy"] {
            let mut ops = home.mv(from, to);
            ops["op"] = op.into();
            let result = home.tool("propose_changes", home.plan(&[ops]));
            assert!(result.is_err(), "{op} {from} {to} {result:?}");
        }
    }
    // A link that is moved first must not open a way out.
    let ops = [
        home.mv("in/way", "in/new"),
        home.mv("in/a.txt", "in/new/a.txt"),
    ];
    assert!(home.tool("propose_changes", home.plan(&ops)).is_err());
    assert!(!home.there("out/a.txt") && home.there("in/a.txt"));
    assert_eq!(fs::read(home.at(SHARES)).unwrap(), shares);

    // Changes that the user made are not for agents to undo.
    assert_eq!(home.nabu(&["move", "in/b.txt", "in/c.txt"]).0, 0);
    assert!(home.tool("undo", json!({})).is_err());
}

#[test]
fn levels() {
    let home = Home::new("auto");
    let plan = home.plan(&[home.mv("in/a.txt", "in/c.txt")]);
    let mut look = plan.clone();
    look["only_preview"] = true.into();
    assert_eq!(
        home.tool("propose_changes", look).unwrap()["status"],
        "preview"
    );
    assert!(home.there("in/a.txt"));
    let done = home.tool("propose_changes", plan.clone()).unwrap();
    assert_eq!(done["status"], "applied");
    assert!(home.there("in/c.txt"));
    let undone = home.tool("undo", json!({"batch": done["batch"]})).unwrap();
    assert_eq!(undone["status"], "undone");
    assert!(home.there("in/a.txt"));

    assert_eq!(home.nabu(&["share", "in", "--level", "read"]).0, 0);
    let error = home.tool("propose_changes", plan).unwrap_err();
    assert!(error.contains("reading only"), "{error}");
    assert!(
        home.tool("read", json!({"path": home.at("in/a.txt")}))
            .is_ok()
    );
    assert_eq!(home.nabu(&["unshare", "in"]).0, 0);
    let error = home.tool("read", json!({"path": home.at("in/a.txt")}));
    assert!(error.unwrap_err().contains("not in a shared folder"));
    let list = home.tool("list", json!({})).unwrap();
    assert_eq!(list["shared_folders"], json!([]));
}

#[test]
fn looking_at_files() {
    let home = Home::new("read");
    let text = home.tool("read", json!({"path": home.at("in/a.txt"), "from_line": 2}));
    let text = text.unwrap();
    assert_eq!(
        (&text["text"], &text["to_line"]),
        (&json!("two needles\n"), &json!(2))
    );

    let same = home
        .tool("find_duplicates", json!({"path": home.at("in")}))
        .unwrap();
    assert_eq!((&same["groups"], &same["wasted"]), (&json!(1), &json!(1)));
    assert_eq!(same["duplicates"][0]["count"], 2);

    let usage = home
        .tool("disk_usage", json!({"path": home.at("in")}))
        .unwrap();
    assert_eq!((&usage["size"], &usage["files"]), (&json!(18), &json!(3)));
    assert_eq!(usage["entries"][0]["name"], "a.txt");

    let names = |input: Value| {
        let mut input = input;
        input["path"] = json!(home.at("in"));
        let found = home.tool("search", input).unwrap()["found"].take();
        let mut names: Vec<_> = found
            .as_array()
            .unwrap()
            .iter()
            .map(|f| Path::new(f["path"].as_str().unwrap()).file_name().unwrap())
            .map(|n| n.to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    assert_eq!(names(json!({"name": "*B.txt"})), ["b.txt", "copy of b.txt"]);
    assert_eq!(names(json!({"kind": "folder"})), ["sub"]);
    assert_eq!(names(json!({"min_size": 2})), ["a.txt"]);
    assert_eq!(names(json!({"modified_before": "2001-01-01"})).len(), 0);
    assert_eq!(names(json!({"modified_after": "2001-01-01"})).len(), 4);

    // A black picture, 2 x 1.
    let picture: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0xd, 0xa, 0x1a, 0xa, 0x0, 0x0, 0x0, 0xd, 0x49, 0x48, 0x44, 0x52,
        0x0, 0x0, 0x0, 0x2, 0x0, 0x0, 0x0, 0x1, 0x8, 0x2, 0x0, 0x0, 0x0, 0x7b, 0x40, 0xe8, 0xdd,
        0x0, 0x0, 0x0, 0xb, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x0, 0x3, 0x0, 0x0,
        0x7, 0x0, 0x1, 0xb2, 0x86, 0xac, 0xf4, 0x0, 0x0, 0x0, 0x0, 0x49, 0x45, 0x4e, 0x44, 0xae,
        0x42, 0x60, 0x82,
    ];
    fs::write(home.at("in/p.png"), picture).unwrap();
    let input = json!({"path": home.at("in/p.png")}).to_string();
    let (code, out) = home.nabu(&["--tool", "read", &input, "-o", "p.jpg"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["width"], 2);
    assert!(
        fs::read(home.at("p.jpg"))
            .unwrap()
            .starts_with(&[0xff, 0xd8])
    );

    // A pipe would block forever.
    if cfg!(target_os = "linux") {
        let pipe = home.at("in/pipe");
        let made = Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        assert!(home.tool("read", json!({"path": pipe})).is_err());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_long_call_can_be_cancelled() {
    let home = Home::new("read");
    for name in ["big1", "big2"] {
        let file = fs::File::create(home.at("in").join(name)).unwrap();
        file.set_len(64 << 30).unwrap();
    }
    let mut client = Client::with_handshake(&home, json!({}));
    let started = std::time::Instant::now();
    let call = client.start_tool("find_duplicates", json!({"path": home.at("in")}));
    std::thread::sleep(std::time::Duration::from_millis(300));
    let cancel = json!({"requestId": call});
    client.send(json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": cancel}));
    client.request("ping", json!({}));
    assert!(started.elapsed().as_secs() < 10);
}

#[test]
fn wrong_messages() {
    let home = Home::new("read");
    let mut client = Client::with_handshake(&home, json!({}));
    for (line, code) in [
        ("{", -32700),
        ("[]", -32600),
        (r#"{"jsonrpc":"2.0","id":1}"#, -32600),
        (r#"{"jsonrpc":"2.0","id":1,"method":"fly"}"#, -32601),
        (
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"rm"}}"#,
            -32602,
        ),
    ] {
        writeln!(client.input.as_mut().unwrap(), "{line}").unwrap();
        assert_eq!(client.next()["error"]["code"], code, "{line}");
    }
    let wrong = client.request(
        "tools/call",
        json!({"name": "list", "arguments": {"pth": "/"}}),
    );
    assert_eq!(wrong["result"]["isError"], true);
}
