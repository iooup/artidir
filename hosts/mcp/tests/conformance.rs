//! Level C conformance (`spec/conformance.md` §3.2): every level C case, as
//! data, against the MCP host over an in-memory duplex stream with an
//! `rmcp` client — once as a stateless client of protocol 2026-07-28, once
//! as a client that initializes. The runner is the only code and
//! special-cases no id. A case the host cannot pass yet is listed, with its
//! reason, in `conformance-pending-c.json`; the run fails when a pending
//! case passes.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use artidir_conformance::{
    DEVICE_SECRET, Pending, Scratch, apply, bound, case_files, check, check_files, contains,
    forbidden_texts, holds, lookup, moment, repo, substitute, unchanged_before, write_device,
};
use artidir_core::rpc::{Config, Ctx, Dispatcher, McpGrants, Principal, SourceConfig};
use artidir_mcp::Options;
use common::{Client, connect_as};
use rmcp::model::{CallToolRequestParams, ReadResourceRequestParams};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;
use std::sync::Arc;

#[tokio::test(flavor = "multi_thread")]
async fn level_c() {
    let repo = repo();
    let mut tally = Pending::load(&repo, "hosts/mcp/tests/conformance-pending-c.json");
    for (file, text) in case_files(&repo, "C") {
        let case: Value =
            serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        let id = case["id"].as_str().unwrap().to_owned();
        let mut errors = Vec::new();
        for stateless in [true, false] {
            if let Err(error) = run(&repo, &case, stateless).await {
                let client = if stateless {
                    "stateless"
                } else {
                    "initialized"
                };
                errors.push(format!("{client}: {error}"));
            }
        }
        let outcome = if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        };
        tally.outcome(&id, outcome);
    }
    tally.finish("level C", "C");
}

/// One run of `case`: what went wrong, if anything.
async fn run(repo: &Path, case: &Value, stateless: bool) -> Result<(), String> {
    let id = case["id"].as_str().unwrap_or("C-?");
    let temp = Scratch::new(&format!(
        "artidir-level-c-{}-{id}-{}",
        std::process::id(),
        if stateless {
            "stateless"
        } else {
            "initialized"
        }
    ));
    let fixture = case["fixture"].as_str().ok_or("no fixture")?;
    let setup = case["setup"].as_array().map_or(&[][..], Vec::as_slice);
    temp.sources(repo, fixture, &BTreeMap::new(), setup)?;
    let main = temp.0.join("main");
    let state = temp.0.join("state");
    fs::create_dir_all(&state).map_err(|e| e.to_string())?;
    let principal = &case["principal"];
    if let Some(settings) = principal.get("settings") {
        fs::write(state.join("agents.json"), settings.to_string()).map_err(|e| e.to_string())?;
    }
    let beside = principal.get("device").filter(|d| d.is_object());
    if let Some(device) = beside {
        write_device(&state, device)?;
    }
    let d = Arc::new(
        Dispatcher::new(Config {
            sources: vec![SourceConfig {
                id: "main".into(),
                root: main.clone(),
            }],
            state: Some(state),
            workspace: None,
        })
        .map_err(|e| format!("{e:?}"))?,
    );
    // The device beside the agent, authenticated as the listener does.
    let device = match beside {
        Some(_) => {
            let ctx = Ctx::background();
            let settings = d.device_settings(&ctx);
            let record = settings
                .authenticate(DEVICE_SECRET)
                .ok_or("the case's device is not in devices.json")?;
            Some(d.mint_device(&ctx, record))
        }
        None => None,
    };
    let client = connect_as(
        d.clone(),
        options(principal)?,
        stateless,
        principal["by"].as_str(),
    )
    .await;
    let roots = forbidden_texts(&temp.0);
    let mut bindings: HashMap<String, String> = HashMap::new();
    let outcome = async {
        for (index, step) in case["steps"]
            .as_array()
            .ok_or("no steps")?
            .iter()
            .enumerate()
        {
            let at = |what: String| format!("step {}: {what}", index + 1);
            step_once(
                &client,
                &d,
                device.as_ref(),
                &main,
                step,
                &mut bindings,
                &roots,
            )
            .await
            .map_err(at)?;
        }
        Ok::<(), String>(())
    }
    .await;
    let _ = client.cancel().await;
    outcome
}

/// The grants a case's principal names (`spec/conformance.md` §3, §3.2).
fn options(principal: &Value) -> Result<Options, String> {
    if principal["kind"] != "mcp" {
        return Err("a level C principal is mcp".into());
    }
    // `as`: the agent the client was started as, whose set in the
    // settings alone it holds.
    let agent = principal["as"].as_str().map(str::to_owned);
    if principal.get("settings").is_some() || agent.is_some() {
        return Ok(Options {
            from_settings: true,
            agent,
            ..Options::default()
        });
    }
    let refs = |key: &str| -> Vec<String> {
        principal[key]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|r| r.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    let flag = |key: &str| principal[key] == true;
    Ok(Options {
        grants: McpGrants {
            read_all: flag("readAll"),
            read: refs("read"),
            apps: refs("apps"),
            edit: refs("allowWrite"),
            edit_everywhere: flag("allowWrite"),
            code: refs("allowCode"),
            create: refs("allowCreate"),
            create_apps: flag("createApps"),
            ..McpGrants::default()
        },
        model_writes: flag("modelWrites"),
        from_settings: false,
        agent: None,
    })
}

async fn step_once(
    client: &Client,
    d: &Dispatcher,
    device: Option<&Principal>,
    main: &Path,
    step: &Value,
    bindings: &mut HashMap<String, String>,
    roots: &[String],
) -> Result<(), String> {
    let expect =
        &bound(step["expect"].as_object().unwrap_or(&Map::new()), bindings).map(Value::Object)?;
    if let Some(action) = step.get("act") {
        if moment(action, bindings)? {
            return Ok(());
        }
        return apply(main, action);
    }
    if let Some(method) = step["call"].as_str() {
        let params = substitute(&step["params"].to_string(), bindings)?;
        let request =
            format!(r#"{{"jsonrpc":"2.0","id":1,"method":"{method}","params":{params}}}"#);
        if step["as"] == "device" {
            let device = device.ok_or("a call as the device needs the principal's device")?;
            let expected = expect.as_object().cloned().unwrap_or_default();
            let unchanged = unchanged_before(&expected, main);
            let response = d.call(&Ctx::background(), device, &request);
            let response: Value =
                serde_json::from_str(response.text().unwrap_or("{}")).unwrap_or_default();
            no_native(&response, roots)?;
            check(&expected, &response, main, &unchanged)
                .map_err(|e| format!("the device's {method}: {e}"))?;
            for (key, path) in step["bind"].as_object().into_iter().flatten() {
                let path = path.as_str().unwrap_or_default();
                let value = lookup(&response["result"], path)
                    .ok_or_else(|| format!("nothing at {path} to bind"))?;
                bindings.insert(key.clone(), value.to_string());
            }
            return Ok(());
        }
        let response = d.call(&Ctx::background(), &Principal::shell(), &request);
        let response: Value =
            serde_json::from_str(response.text().unwrap_or("{}")).unwrap_or_default();
        if let Some(error) = response.get("error") {
            return Err(format!("the shell's {method}: {error}"));
        }
        let result = &response["result"];
        if !expect["result"].is_null() && !contains(result, &expect["result"]) {
            return Err(format!(
                "the shell's {method}: {result} lacks {}",
                expect["result"]
            ));
        }
        never(expect, result)?;
        for (key, path) in step["bind"].as_object().into_iter().flatten() {
            let path = path.as_str().unwrap_or_default();
            let value = lookup(result, path).ok_or_else(|| format!("nothing at {path} to bind"))?;
            bindings.insert(key.clone(), value.to_string());
        }
        return Ok(());
    }
    if let Some(name) = step["tool"].as_str() {
        let text = substitute(&step["arguments"].to_string(), bindings)?;
        let arguments: Map<String, Value> =
            serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let expected = expect.as_object().cloned().unwrap_or_default();
        let unchanged = unchanged_before(&expected, main);
        let result = client
            .call_tool(CallToolRequestParams::new(name.to_owned()).with_arguments(arguments))
            .await
            .map_err(|e| format!("{name}: {e}"))?;
        let result = serde_json::to_value(result).map_err(|e| e.to_string())?;
        no_native(&result, roots)?;
        check_tool(expect, &result)?;
        check_files(&expected, main, &unchanged)?;
        for (key, path) in step["bind"].as_object().into_iter().flatten() {
            let path = path.as_str().unwrap_or_default();
            let value =
                lookup(&result, path).ok_or_else(|| format!("nothing at {path} to bind"))?;
            bindings.insert(key.clone(), value.to_string());
        }
        return Ok(());
    }
    if let Some(what) = step["list"].as_str() {
        let listed = match what {
            "tools" => {
                serde_json::to_value(client.list_all_tools().await.map_err(|e| e.to_string())?)
            }
            _ => serde_json::to_value(
                client
                    .list_all_resources()
                    .await
                    .map_err(|e| e.to_string())?,
            ),
        }
        .map_err(|e| e.to_string())?;
        no_native(&listed, roots)?;
        let items = listed.as_array().cloned().unwrap_or_default();
        for wanted in expect["include"].as_array().into_iter().flatten() {
            if !items.iter().any(|item| contains(item, wanted)) {
                return Err(format!("no listed {what} has {wanted}"));
            }
        }
        for name in expect["exclude"].as_array().into_iter().flatten() {
            if items
                .iter()
                .any(|item| &item["name"] == name || &item["uri"] == name)
            {
                return Err(format!("{name} is listed"));
            }
        }
        return never(expect, &listed);
    }
    if let Some(uri) = step["read"].as_str() {
        let read = client
            .read_resource(ReadResourceRequestParams::new(uri.to_owned()))
            .await;
        return match (read, expect["error"] == true) {
            (Err(_), true) => Ok(()),
            (Err(error), false) => Err(format!("{uri}: {error}")),
            (Ok(_), true) => Err(format!("{uri} was read")),
            (Ok(read), false) => {
                let read = serde_json::to_value(read).map_err(|e| e.to_string())?;
                no_native(&read, roots)?;
                if !expect["result"].is_null() && !contains(&read, &expect["result"]) {
                    return Err(format!("{read} lacks {}", expect["result"]));
                }
                never(expect, &read)
            }
        };
    }
    Err("a step is a tool, a list, a read, an act, or a call".into())
}

/// A tool result against `expect` (`spec/conformance.md` §3.2).
fn check_tool(expect: &Value, result: &Value) -> Result<(), String> {
    let structured = &result["structuredContent"];
    let failed = result["isError"] == true;
    match expect.get("error") {
        Some(error) => {
            if !failed {
                return Err(format!("not an error: {result}"));
            }
            if structured["reason"] != error["reason"] {
                return Err(format!(
                    "reason {}, not {}",
                    structured["reason"], error["reason"]
                ));
            }
            if let Some(data) = error.get("data")
                && !contains(structured, data)
            {
                return Err(format!("{structured} lacks {data}"));
            }
        }
        None if failed => return Err(format!("an error: {structured}")),
        None => {}
    }
    if let Some(wanted) = expect.get("result")
        && !contains(structured, wanted)
    {
        return Err(format!("{structured} lacks {wanted}"));
    }
    if let Some(start) = expect["text"].as_str() {
        let text = result["content"][0]["text"].as_str().unwrap_or_default();
        if !text.starts_with(start) {
            return Err(format!("the text mirror {text:?} does not begin {start:?}"));
        }
    }
    if let Some(name) = expect["textAtMost"].as_str() {
        let limit = artidir_core::limits::ALL
            .iter()
            .find(|l| l.name == name)
            .ok_or_else(|| format!("spec/limits.md names no {name}"))?;
        let bytes: usize = result["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| item["text"].as_str())
            .map(str::len)
            .sum();
        if u64::try_from(bytes).unwrap_or(u64::MAX) > limit.value {
            return Err(format!(
                "the text mirror holds {bytes} bytes, above {name} ({})",
                limit.value
            ));
        }
    }
    if let Some(wanted) = expect["contentBytes"].as_u64() {
        let content = structured["content"]
            .as_str()
            .ok_or("structuredContent carries no text content")?;
        if u64::try_from(content.len()).ok() != Some(wanted) {
            return Err(format!(
                "structuredContent's content holds {} bytes, not {wanted}",
                content.len()
            ));
        }
    }
    never(expect, result)
}

fn never(expect: &Value, sent: &Value) -> Result<(), String> {
    let text = sent.to_string();
    for word in expect["never"].as_array().into_iter().flatten() {
        let word = word.as_str().unwrap_or_default();
        if text.contains(word) {
            return Err(format!("{word:?} was sent"));
        }
    }
    for word in expect["contains"].as_array().into_iter().flatten() {
        let word = word.as_str().unwrap_or_default();
        if !holds(sent, word) {
            return Err(format!("no string sent contains {word:?}"));
        }
    }
    Ok(())
}

/// Fails when `sent` carries a native path of the run's scratch directory.
fn no_native(sent: &Value, roots: &[String]) -> Result<(), String> {
    let text = sent.to_string();
    match roots.iter().find(|root| text.contains(root.as_str())) {
        Some(_) => Err(format!("a native path was sent: {text}")),
        None => Ok(()),
    }
}
