//! Level A conformance (`spec/conformance.md`): every case in
//! `conformance/cases/` run against the dispatcher in-process, through the
//! public API only. The runner is shared with the helper channel's
//! (`conformance/runner`).

use artidir_conformance as runner;
use artidir_core::rpc::{
    CliGrants, Config, Ctx, Dispatcher, McpGrants, Notification, Principal, SourceConfig,
};
use runner::Host;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::Duration;

/// The core, called in-process, the notifications of each principal it
/// named, and the name and the run each declares, as `artidir put --by`
/// and `--run` do, and an MCP client's `clientInfo.name` and the run its
/// host minted.
struct InProcess(
    Dispatcher,
    HashMap<Principal, Receiver<Notification>>,
    HashMap<Principal, Declared>,
);

/// What a principal declares with each call: a name, and a run.
#[derive(Default)]
struct Declared {
    by: Option<String>,
    run: Option<String>,
}

impl InProcess {
    /// `principal`, whose notifications are kept from now on.
    fn named(&mut self, principal: Principal) -> Principal {
        let received = self.0.notifications(&principal);
        self.1.insert(principal.clone(), received);
        principal
    }

    /// The device the runner wrote in `devices.json`, authenticated by its
    /// secret and minted, as the listener does at its hello.
    fn device(&mut self, ctx: &Ctx) -> Result<Principal, String> {
        let settings = self.0.device_settings(ctx);
        let record = settings
            .authenticate(runner::DEVICE_SECRET)
            .ok_or("the device's secret authenticates no one")?;
        Ok(self.0.mint_device(ctx, record))
    }

    /// The Agents settings a case's principal gives, if any, written by the
    /// shell as the desktop app writes them.
    fn settle(&mut self, ctx: &Ctx, principal: &Value) -> Result<(), String> {
        let Some(settings) = principal.get("settings") else {
            return Ok(());
        };
        let request = serde_json::json!({
            "jsonrpc": "2.0", "id": 0, "method": "access.set",
            "params": {"access": settings, "baseRevision": null},
        });
        let answer = self.0.call(ctx, &Principal::shell(), &request.to_string());
        let text = answer.text().unwrap_or_default().to_owned();
        if !text.contains("\"result\"") {
            return Err(format!("the settings were refused: {text}"));
        }
        Ok(())
    }

    /// `principal`, which declares the name and the run a case gives it, if
    /// any.
    fn declaring(&mut self, principal: Principal, case: &Value) -> Principal {
        let text = |key: &str| case[key].as_str().map(str::to_owned);
        let declared = Declared {
            by: text("by"),
            run: text("run"),
        };
        self.2.insert(principal.clone(), declared);
        self.named(principal)
    }
}

fn texts(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|i| i.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

impl Host for InProcess {
    type Who = Principal;

    fn start(sources: &[(String, PathBuf)], state: &Path) -> Result<InProcess, String> {
        let dispatcher = Dispatcher::new(Config {
            sources: sources
                .iter()
                .map(|(id, root)| SourceConfig {
                    id: id.clone(),
                    root: root.clone(),
                })
                .collect(),
            state: Some(state.to_path_buf()),
            workspace: None,
        })
        .map_err(|e| format!("dispatcher: {e}"))?
        .with_log(|_| {});
        let mut host = InProcess(dispatcher, HashMap::new(), HashMap::new());
        host.named(Principal::shell());
        Ok(host)
    }

    fn start_machine(workspace: &Path, state: &Path) -> Result<InProcess, String> {
        let dispatcher = Dispatcher::new(Config {
            sources: Vec::new(),
            state: Some(state.to_path_buf()),
            workspace: Some(workspace.to_path_buf()),
        })
        .map_err(|e| format!("dispatcher: {e}"))?
        .with_log(|_| {});
        let mut host = InProcess(dispatcher, HashMap::new(), HashMap::new());
        host.named(Principal::shell());
        Ok(host)
    }

    /// The shell directly; a guest the way the desktop host mints it (the
    /// shell opens the app and the instance id is the principal), or the
    /// way the device listener does when a device opens it; a device as
    /// the listener mints it, from its record in `devices.json` and its
    /// secret; the CLI and an MCP client through the public minting API,
    /// from the fields that stand for their flags
    /// (`spec/conformance.md` §3).
    fn principal(
        &mut self,
        principal: &Value,
        roots: &[String],
    ) -> Result<Option<Principal>, String> {
        let ctx = Ctx::background();
        match principal["kind"].as_str() {
            Some("shell") => Ok(Some(Principal::shell())),
            Some("guest") if runner::device_of(principal).is_some() => {
                let device = self.device(&ctx)?;
                let instance = runner::open_guest_as(self, &device, principal, roots)?;
                Ok(Some(self.named(Principal::guest(&instance))))
            }
            Some("guest") => {
                let instance = runner::open_guest(self, principal, roots)?;
                Ok(Some(self.named(Principal::guest(&instance))))
            }
            Some("device") => {
                let device = self.device(&ctx)?;
                Ok(Some(self.named(device)))
            }
            Some("cli") => {
                let main = |key: &str| principal[key].as_str().map(|rel| format!("main:{rel}"));
                // `artidir put --propose --as`: the agent's name, which
                // the Agents settings must hold.
                self.settle(&ctx, principal)?;
                let grants = CliGrants {
                    named: Vec::new(),
                    put: main("put"),
                    delete: main("delete"),
                    propose: principal["as"].as_str().map(str::to_owned),
                };
                let minted = self.0.mint_cli(&ctx, &grants).map_err(|e| e.to_string())?;
                Ok(Some(self.declaring(minted, principal)))
            }
            Some("mcp") => {
                let (edit, edit_everywhere) = match &principal["allowWrite"] {
                    Value::Bool(all) => (Vec::new(), *all),
                    other => (texts(other), false),
                };
                // The set the principal is started as, `artidir mcp --as`,
                // or the shared one.
                self.settle(&ctx, principal)?;
                let agent = principal["as"].as_str();
                let grants = if principal.get("settings").is_some() || agent.is_some() {
                    self.0.agent_settings(&ctx, agent).grants
                } else {
                    McpGrants {
                        read_all: principal["readAll"].as_bool().unwrap_or(false),
                        read: texts(&principal["read"]),
                        apps: texts(&principal["apps"]),
                        edit,
                        edit_everywhere,
                        code: texts(&principal["allowCode"]),
                        create: texts(&principal["allowCreate"]),
                        create_apps: principal["createApps"].as_bool().unwrap_or(false),
                        ..McpGrants::default()
                    }
                };
                let minted = self
                    .0
                    .mint_mcp(&ctx, "conformance", &grants)
                    .map_err(|e| e.to_string())?;
                Ok(Some(self.declaring(minted, principal)))
            }
            Some(kind) => Err(format!("no principal of kind {kind}")),
            None => Err("a principal has a kind".into()),
        }
    }

    fn call(&mut self, who: &Principal, request: &str) -> Result<String, String> {
        let mut ctx = Ctx::background();
        if let Some(declared) = self.2.get(who) {
            if let Some(by) = &declared.by {
                ctx = ctx.declaring(by);
            }
            if let Some(run) = &declared.run {
                ctx = ctx.running(run);
            }
        }
        let response = self.0.call(&ctx, who, request);
        response
            .text()
            .map(str::to_owned)
            .ok_or_else(|| "no response".to_owned())
    }

    fn shell(&mut self) -> Principal {
        Principal::shell()
    }

    fn notification(&mut self, who: &Principal, wait: Duration) -> Result<Option<String>, String> {
        let received = self
            .1
            .get(who)
            .ok_or("no notifications kept for that principal")?;
        Ok(received
            .recv_timeout(wait)
            .ok()
            .map(|n| n.text().to_owned()))
    }
}

#[test]
fn level_a() {
    runner::level_a::<InProcess>("level A", "core/tests/conformance-pending.json");
}
