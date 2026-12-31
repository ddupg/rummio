//! Exercise the actual stdio transport without retrieving cloud credentials.
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Command, Stdio},
};

fn server(home: &Path, executable: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(executable);
    cmd.args(args);
    cmd.env_clear()
        .env("HOME", home)
        .env("RUMMIO_GRANT", "test-grant")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    cmd
}

#[test]
fn launch_and_revoke_across_processes() {
    exercise(Path::new(env!("CARGO_BIN_EXE_rummio-mcp")), &[]);
    if let Some(app) = std::env::var_os("RUMMIO_TEST_APP") {
        let bin = Path::new(&app).join("Contents/MacOS");
        exercise(&bin.join("rummio"), &["--mcp"]);
        exercise(&bin.join("rummio-mcp"), &[]);
    }
}

fn exercise(executable: &Path, args: &[&str]) {
    let home = tempfile::tempdir().unwrap();
    assert!(
        !server(home.path(), executable, args)
            .status()
            .unwrap()
            .success()
    );
    let file = home
        .path()
        .join("Library/Application Support/Rummio/rummio.sqlite3");
    assert!(file.exists());
    let db = Connection::open(file).unwrap();
    let id = "d3341910-02bc-41bc-a94b-ff1d17e3945e";
    let config = json!({"id":id,"revision":1,"provider":"Tos","name":"test","regions":[{"code":"cn-beijing","network":"Public","custom_endpoint":"","enabled":true,"discover":false}],"buckets":[{"name":"test-bucket","region":"cn-beijing","manual":true}]});
    db.execute(
        "INSERT INTO accounts VALUES (?1,'test',1,?2,?3)",
        params![id, config.to_string(), format!("{id}/unused")],
    )
    .unwrap();
    db.execute("INSERT INTO grants(id,digest,name,account,revision,bucket,prefix) VALUES ('g',?1,'agent',?2,1,'test-bucket','allowed/')",params![Sha256::digest(b"test-grant").to_vec(),id]).unwrap();
    let mut child = server(home.path(), executable, args).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut rpc = |id: u32, method: &str, params: Value| {
        let mut message = json!({"jsonrpc":"2.0","method":method,"params":params});
        if id != 0 {
            message["id"] = id.into();
        }
        writeln!(stdin, "{message}").unwrap();
        if id == 0 {
            return Value::Null;
        }
        let mut output = String::new();
        stdout.read_line(&mut output).unwrap();
        assert!(!output.contains("test-grant") && !output.contains("unused"));
        serde_json::from_str::<Value>(&output).unwrap()
    };
    let init = rpc(
        1,
        "initialize",
        json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"fixture","version":"1"}}),
    );
    assert!(
        init["result"]["capabilities"]["tools"].is_object(),
        "{init}"
    );
    rpc(0, "notifications/initialized", json!({}));
    let tools = rpc(2, "tools/list", json!({}));
    assert!(
        tools["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "list_objects")
    );
    let request = json!({"name":"list_locations","arguments":{}});
    let visible = rpc(3, "tools/call", request.clone());
    assert!(
        visible["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("allowed/")
    );
    let denied = rpc(
        4,
        "tools/call",
        json!({"name":"list_objects","arguments":{"prefix":"other/"}}),
    );
    assert_eq!(denied["result"]["isError"], true);
    let bad = rpc(
        5,
        "tools/call",
        json!({"name":"object_properties","arguments":{"key":"allowed/a","bucket":"other"}}),
    );
    assert!(bad.get("error").is_some() || bad["result"]["isError"] == true);
    let tables = json!({"name":"list_tables","arguments":{}});
    assert_eq!(
        rpc(7, "tools/call", tables.clone())["result"]["isError"],
        true
    );
    db.execute("INSERT INTO preview_grants VALUES ('g')", [])
        .unwrap();
    db.execute("INSERT INTO namespaces VALUES(1,NULL,'local')", [])
        .unwrap();
    db.execute(
        "INSERT INTO tables VALUES(1,1,'visible','Lance',?1,'test-bucket','allowed/t.lance/')",
        [id],
    )
    .unwrap();
    db.execute(
        "INSERT INTO tables VALUES(2,1,'hidden','Lance',?1,'test-bucket','other/t.lance/')",
        [id],
    )
    .unwrap();
    let listed = rpc(8, "tools/call", tables);
    let text = listed["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("visible") && !text.contains("hidden"));
    let describe = |name: &str| json!({"name":"describe_table","arguments":{"namespace":["local"],"name":name}});
    assert_eq!(
        rpc(9, "tools/call", describe("hidden"))["result"]["isError"],
        true
    );
    assert!(
        rpc(10, "tools/call", describe("visible"))["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("t.lance/")
    );
    #[cfg(feature = "parquet")]
    {
        for tool in ["sample_table", "table_schema", "preview_file"] {
            assert!(
                tools["result"]["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|t| t["name"] == tool)
            );
        }
        let file =
            json!({"name":"preview_file","arguments":{"key":"outside/file.parquet","page":{}}});
        assert_eq!(rpc(11, "tools/call", file)["result"]["isError"], true);
    }
    db.execute("DELETE FROM grants", []).unwrap();
    let revoked = rpc(6, "tools/call", request);
    assert_eq!(revoked["result"]["isError"], true);
    drop(stdin);
    assert!(child.wait().unwrap().success());
}
