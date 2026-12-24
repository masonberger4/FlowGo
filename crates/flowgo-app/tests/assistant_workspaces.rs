//! An assistant that opens and makes workspaces, and what keeps the work of
//! the person at the screen safe while it does.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_app::assistant::{call_tool, tools::Outcome};
use flowgo_app::{AppError, Reply, Session, SessionConfig, dispatch};
use serde_json::{Value, json};

struct Desk {
    session: Session,
    dir: PathBuf,
}

/// FlowGo with the workspace "one" open, which holds one sample.
fn desk(name: &str) -> Desk {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "flowgo-workspaces-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let desk = Desk {
        session: Session::new(SessionConfig::under(dir.join("app"))),
        dir,
    };
    desk.command("workspace.create", json!({ "path": desk.path("one") }))
        .unwrap();
    desk.command("samples.add", json!({ "paths": [fixture()] }))
        .unwrap();
    desk
}

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../flowgo-fcs/tests/data/public/fortessa_fcs3.0_float_be.fcs")
}

impl Desk {
    fn path(&self, name: &str) -> String {
        self.dir.join(format!("{name}.flowgo")).display().to_string()
    }

    /// A command of the interface.
    fn command(&self, command: &str, arguments: Value) -> Result<Value, AppError> {
        dispatch(&self.session, command, arguments).map(|reply| match reply {
            Reply::Json(value) => value,
            Reply::Frame(frame) => frame.header,
        })
    }

    fn call(&self, tool: &str, arguments: Value) -> Outcome {
        call_tool(&self.session, "mcp", tool, arguments)
    }

    fn tool(&self, tool: &str, arguments: Value) -> Value {
        let outcome = self.call(tool, arguments);
        assert!(!outcome.error, "{tool}: {}", outcome.text);
        serde_json::from_str(&outcome.text).unwrap()
    }

    fn open(&self) -> String {
        let state = self.command("workspace.state", json!({})).unwrap();
        state["name"].as_str().unwrap_or("").to_owned()
    }

    fn first_sample(&self) -> u64 {
        self.command("samples.list", json!({})).unwrap()[0]["id"]
            .as_u64()
            .unwrap()
    }
}

fn gate(sample: u64, name: &str) -> Value {
    json!({ "sample": sample, "name": name, "gate": { "type": "rectangle", "x": 0, "y": 1, "x_range": {}, "y_range": {} } })
}

#[test]
fn closing_the_open_workspace_needs_a_yes_and_loses_nothing() {
    let d = desk("switch");
    d.tool("add_gate", gate(d.first_sample(), "Mine"));

    let held = d.call("create_workspace", json!({ "path": d.path("two") }));
    assert!(held.held, "{}", held.text);
    assert!(held.text.contains("one is open"), "{}", held.text);
    assert_eq!(d.open(), "one");
    assert!(!d.dir.join("two.flowgo").exists());

    // The ending is added, and the reply says what was closed.
    let two = d.path("two");
    let made = d.tool(
        "create_workspace",
        json!({ "path": two.trim_end_matches(".flowgo"), "confirmed": true }),
    );
    assert_eq!(made["open"]["path"], two);
    assert_eq!(made["open"]["samples"], 0);
    assert_eq!(made["closed"]["name"], "one");

    let known = d.tool("list_workspaces", json!({}));
    assert_eq!(known["open"]["name"], "two");
    assert_eq!(known["opened_before"][1]["path"], d.path("one"));

    // Back again: the gate and its undo are there.
    assert!(d.call("open_workspace", json!({ "path": d.path("one") })).held);
    let back = d.tool(
        "open_workspace",
        json!({ "path": d.path("one"), "confirmed": true }),
    );
    assert_eq!(back["open"]["samples"], 1);
    let tree = d.tool("gating_tree", json!({ "sample": d.first_sample() }));
    assert_eq!(tree["populations"][0]["name"], "Mine");
    assert!(
        d.tool("history", json!({}))[0]["label"]
            .as_str()
            .unwrap()
            .contains("Mine")
    );

    // The one that is open already closes nothing, so it needs no yes.
    let same = d.tool("open_workspace", json!({ "path": d.path("one") }));
    assert_eq!(same["note"], "It was open already.");
    // Nor does one when nothing is open.
    d.command("workspace.close", json!({})).unwrap();
    d.tool("open_workspace", json!({ "path": two }));
}

#[test]
fn a_step_that_cannot_run_says_why_and_asks_nobody() {
    let d = desk("wrong");
    let wsp = d.dir.join("old.wsp");
    fs::write(&wsp, "x").unwrap();
    let nowhere = d.dir.join("no such folder/new.flowgo");
    for (tool, arguments, why) in [
        (
            "open_workspace",
            json!({ "path": d.path("missing") }),
            "not found",
        ),
        ("open_workspace", json!({ "path": "one.flowgo" }), "full path"),
        ("open_workspace", json!({ "path": wsp }), "from_flowjo"),
        ("open_workspace", json!({ "path": fixture() }), "ends in .flowgo"),
        (
            "create_workspace",
            json!({ "path": d.path("one") }),
            "does not replace",
        ),
        ("create_workspace", json!({ "path": nowhere }), "no folder"),
        ("create_workspace", json!({}), "full path"),
        (
            "create_workspace",
            json!({ "path": d.path("new"), "from_flowjo": d.dir.join("gone.wsp") }),
            "not found",
        ),
    ] {
        let said = d.call(tool, arguments);
        assert!(said.error && !said.held, "{}", said.text);
        assert!(said.text.contains(why), "{}", said.text);
    }
    // A FlowJo file that cannot be read leaves the open workspace in place
    // and makes no file.
    let broken = d.call(
        "create_workspace",
        json!({ "path": d.path("new"), "from_flowjo": wsp, "confirmed": true }),
    );
    assert!(broken.error, "{}", broken.text);
    assert_eq!(d.open(), "one");
    assert!(!d.dir.join("new.flowgo").exists());
}

#[test]
fn a_flowjo_workspace_comes_in_as_a_new_one() {
    let d = desk("flowjo");
    d.tool("add_gate", gate(d.first_sample(), "Everything"));
    let wsp = d.dir.join("from flowgo.wsp");
    d.tool("save_flowjo_workspace", json!({ "path": wsp }));
    let made = d.tool(
        "create_workspace",
        json!({ "path": d.path("copy"), "from_flowjo": wsp, "confirmed": true }),
    );
    assert_eq!(made["from_flowjo"]["samples"], 1, "{made}");
    assert_eq!(made["from_flowjo"]["populations"], 1);
    assert_eq!(made["open"]["samples"], 1);
    assert_eq!(d.open(), "copy");
}

#[test]
fn what_the_screen_meant_for_one_workspace_never_lands_in_another() {
    let d = desk("screen");
    let sample = d.first_sample();
    let on_screen = d.path("one");
    let with = |mut arguments: Value, path: &str| {
        arguments["$workspace"] = json!(path);
        arguments
    };
    d.command("gates.add", with(gate(sample, "Before"), &on_screen))
        .unwrap();

    // The assistant moves on while the screen still shows the first one.
    d.tool(
        "create_workspace",
        json!({ "path": d.path("two"), "confirmed": true }),
    );
    d.tool("add_samples", json!({ "paths": [fixture()] }));
    // Ids start again, so the same id is a sample here as well.
    assert_eq!(d.first_sample(), sample);

    let wsp = d.dir.join("one.wsp");
    for (command, arguments) in [
        ("gates.add", gate(sample, "Late")),
        ("samples.remove", json!({ "ids": [sample] })),
        ("history.undo", json!({})),
        ("gates.tree", json!({ "sample": sample })),
        ("flowjo.save", json!({ "path": wsp })),
    ] {
        let error = d.command(command, with(arguments, &on_screen)).unwrap_err();
        assert_eq!(error.code, "other_workspace", "{command}: {error}");
    }
    assert!(!wsp.exists());
    assert_eq!(d.first_sample(), sample);
    let tree = d.command("gates.tree", json!({ "sample": sample })).unwrap();
    assert_eq!(tree["populations"], json!([]));

    // Once the screen has caught up its commands go through.
    let state = d.command("workspace.state", with(json!({}), &on_screen)).unwrap();
    let path = state["path"].as_str().unwrap();
    d.command("gates.add", with(gate(sample, "Now"), path)).unwrap();
    // And a person can open a workspace from a screen that is behind.
    d.command(
        "workspace.open",
        with(json!({ "path": on_screen }), &d.path("gone")),
    )
    .unwrap();
    let tree = d.command("gates.tree", json!({ "sample": sample })).unwrap();
    assert_eq!(tree["populations"].as_array().unwrap().len(), 1);
}

#[test]
fn an_agent_stops_once_when_the_person_opened_another_workspace() {
    let d = desk("agent");
    let sample = d.first_sample();
    d.tool("begin_job", json!({ "label": "Gate it" }));
    d.tool("add_gate", gate(sample, "Agent"));
    d.command("workspace.create", json!({ "path": d.path("two") }))
        .unwrap();
    d.command("samples.add", json!({ "paths": [fixture()] })).unwrap();

    let stopped = d.call("add_gate", gate(sample, "Lost"));
    assert!(
        stopped.error && stopped.text.contains("Another workspace"),
        "{}",
        stopped.text
    );
    // The job of the other workspace is over, and the agent can go on.
    d.tool("add_gate", gate(sample, "Told"));
    let labels = d.tool("history", json!({}));
    assert!(!labels.to_string().contains("Gate it"), "{labels}");

    // A yes to closing one workspace is not a yes to closing the next.
    assert!(d.call("open_workspace", json!({ "path": d.path("one") })).held);
    d.command("workspace.create", json!({ "path": d.path("three") }))
        .unwrap();
    let held = d.call(
        "open_workspace",
        json!({ "path": d.path("one"), "confirmed": true }),
    );
    assert!(held.held && held.text.contains("three is open"), "{}", held.text);
}

#[test]
fn a_long_command_does_not_finish_in_another_workspace() {
    let d = desk("long");
    // Many copies, so that reading them takes longer than opening a file.
    let folder = d.dir.join("many");
    fs::create_dir_all(&folder).unwrap();
    let bytes = fs::read(fixture()).unwrap();
    for at in 0..400 {
        let mut copy = bytes.clone();
        let last = copy.len() - 1 - at % 64;
        copy[last] = copy[last].wrapping_add(1 + (at / 64) as u8);
        fs::write(folder.join(format!("{at}.fcs")), copy).unwrap();
    }
    let one = d.path("one");
    std::thread::scope(|scope| {
        let adding =
            scope.spawn(|| d.command("samples.add", json!({ "paths": [folder], "$workspace": one })));
        d.command("workspace.create", json!({ "path": d.path("two") }))
            .unwrap();
        // Either it was done before the other workspace opened, or it was
        // refused: never samples in the wrong one.
        match adding.join().unwrap() {
            Ok(report) => assert_eq!(report["state"]["name"], "one"),
            Err(error) => assert!(
                ["other_workspace", "no_workspace"].contains(&error.code),
                "{error}"
            ),
        }
    });
    assert_eq!(d.open(), "two");
    assert_eq!(d.command("samples.list", json!({})).unwrap(), json!([]));
}
