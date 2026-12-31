//! `artidir device`: the devices that may reach this machine's core,
//! managed at its terminal, for a machine with no window (decision 54,
//! `spec/cli.md` §1). Each subcommand does what the shell's `devices.*`
//! call does, and nothing else: the command starts a core helper of its
//! own, `artidir core --stdio`, and owns its standard input, so it is the
//! shell by the rule that already makes one (`spec/api.md` §1), and the
//! only methods it can name are `devices.get`, `devices.add`,
//! `devices.renew`, and `devices.set`.
//!
//! `add` and `renew` print the device's secret once, on standard output,
//! with the link that pairs (`spec/cli.md` §5.1) where the record says how
//! devices reach this machine. Nothing else it prints names a secret, and
//! nothing keeps one.

use crate::machine::{self, Failure, emit, pretty};
use crate::terminal::shown as escaped;
use artidir_core::report::REPORT_VERSION;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitCode, Stdio};

#[derive(clap::Subcommand)]
pub enum Device {
    /// List the devices that may reach this machine, and whether the
    /// listener is on.
    List {
        /// Print { reportVersion, devices, revision }.
        #[arg(long)]
        json: bool,
    },
    /// Add a device: print its secret, once, and the link that pairs.
    Add {
        /// The name of the device.
        name: String,
        /// It holds everything a device may be given, now and later: every
        /// app's data, documents, and the folders added to artidir.
        #[arg(long, conflicts_with = "apps")]
        everything: bool,
        /// An app in main whose data/ it may write (repeatable).
        #[arg(long = "app", value_name = "REF")]
        apps: Vec<String>,
        /// Print { reportVersion, id, name, secret, link? }.
        #[arg(long)]
        json: bool,
    },
    /// Change a device: its name, whether it holds everything, its apps,
    /// whether it may write documents.
    Set {
        /// The device's id, or its name.
        device: String,
        /// Its new name.
        #[arg(long, value_name = "NAME")]
        name: Option<String>,
        /// It holds everything a device may be given, now and later.
        #[arg(long, conflicts_with = "no_everything")]
        everything: bool,
        /// It holds only what it is given by name.
        #[arg(long)]
        no_everything: bool,
        /// An app in main whose data/ it may write, in place of those it
        /// had (repeatable).
        #[arg(long = "app", value_name = "REF", conflicts_with = "no_apps")]
        apps: Vec<String>,
        /// It may write the data of no app.
        #[arg(long)]
        no_apps: bool,
        /// It may write Markdown and text files outside every app folder.
        #[arg(long, conflicts_with = "no_documents")]
        documents: bool,
        /// It may write no document.
        #[arg(long)]
        no_documents: bool,
        /// Print { reportVersion, devices, revision }.
        #[arg(long)]
        json: bool,
    },
    /// Give a device a new secret: print it, once, and the link that pairs.
    Renew {
        /// The device's id, or its name.
        device: String,
        /// Print { reportVersion, id, name, secret, link? }.
        #[arg(long)]
        json: bool,
    },
    /// Remove a device.
    Remove {
        /// The device's id, or its name.
        device: String,
        /// Print { reportVersion, devices, revision }.
        #[arg(long)]
        json: bool,
    },
    /// Turn the listener on, at a port, and say how devices reach this
    /// machine.
    On {
        /// The listener's port on loopback, 1024 to 65535.
        #[arg(long, value_name = "PORT")]
        port: Option<u16>,
        /// The name or address devices use for this machine, which only
        /// the pairing link carries.
        #[arg(long, value_name = "HOST", conflicts_with = "no_reach")]
        reach: Option<String>,
        /// The port the user's carrier forwards to the listener, when it
        /// is not the listener's own.
        #[arg(long, value_name = "PORT", requires = "reach")]
        reach_port: Option<u16>,
        /// Forget how devices reach this machine.
        #[arg(long)]
        no_reach: bool,
        /// Print { reportVersion, devices, revision }.
        #[arg(long)]
        json: bool,
    },
    /// Turn the listener off.
    Off {
        /// Print { reportVersion, devices, revision }.
        #[arg(long)]
        json: bool,
    },
}

pub fn run(device: Device) -> ExitCode {
    let json = match &device {
        Device::List { json }
        | Device::Add { json, .. }
        | Device::Set { json, .. }
        | Device::Renew { json, .. }
        | Device::Remove { json, .. }
        | Device::On { json, .. }
        | Device::Off { json } => *json,
    };
    match act(device) {
        Ok(text) => emit(&text),
        Err(failure) => failure.report("device", json),
    }
}

fn act(device: Device) -> Result<String, Failure> {
    // Machine state that cannot be opened is said as every command says
    // it, before a helper starts.
    machine::config(&[], None, None).and_then(machine::core)?;
    let mut helper = Helper::start()?;
    match device {
        Device::List { json } => {
            let (devices, revision) = helper.get()?;
            Ok(shown(&devices, Some(&revision), json))
        }
        Device::Add {
            name,
            everything,
            apps,
            json,
        } => {
            let added = helper.call(Method::Add { name, everything })?;
            let id = text(&added["id"]);
            let mut devices = added["devices"].clone();
            if !apps.is_empty() {
                let at = position(&devices, &id)?;
                devices["devices"][at]["apps"] = json!(apps);
                let base = added["revision"].clone();
                if let Err(refused) = helper.call(Method::Set {
                    devices: devices.clone(),
                    base,
                }) {
                    // A device added without what was asked for is taken
                    // away again, and its secret is never shown.
                    if !helper.forget(&id) {
                        eprintln!(
                            "artidir device: the device {id} was added without its apps and stays, with a secret no one was shown; artidir device remove {id} removes it"
                        );
                    }
                    return Err(refused);
                }
            }
            Ok(secret_shown(&devices, &added, json))
        }
        Device::Set {
            device,
            name,
            everything,
            no_everything,
            apps,
            no_apps,
            documents,
            no_documents,
            json,
        } => {
            let (mut devices, revision) = helper.get()?;
            let at = named(&devices, &device)?;
            let entry = &mut devices["devices"][at];
            if let Some(name) = name {
                entry["name"] = json!(name);
            }
            if everything {
                entry["everything"] = json!(true);
            } else if no_everything {
                remove(entry, "everything");
            }
            if no_apps {
                remove(entry, "apps");
            } else if !apps.is_empty() {
                entry["apps"] = json!(apps);
            }
            if documents {
                entry["documents"] = json!(true);
            } else if no_documents {
                remove(entry, "documents");
            }
            helper.set(devices, revision, json)
        }
        Device::Renew { device, json } => {
            let (devices, _) = helper.get()?;
            let id = text(&devices["devices"][named(&devices, &device)?]["id"]);
            let renewed = helper.call(Method::Renew { id })?;
            Ok(secret_shown(&renewed["devices"], &renewed, json))
        }
        Device::Remove { device, json } => {
            let (mut devices, revision) = helper.get()?;
            let at = named(&devices, &device)?;
            if let Some(list) = devices["devices"].as_array_mut() {
                list.remove(at);
            }
            helper.set(devices, revision, json)
        }
        Device::On {
            port,
            reach,
            reach_port,
            no_reach,
            json,
        } => {
            let (mut devices, revision) = helper.get()?;
            if let Some(port) = port {
                devices["port"] = json!(port);
            } else if devices["port"].is_null() {
                return Err(Failure::Usage(
                    "the listener has no port yet: artidir device on --port <port>".to_owned(),
                ));
            }
            if let Some(host) = reach {
                let mut said = json!({ "host": host });
                if let Some(port) = reach_port {
                    said["port"] = json!(port);
                }
                devices["reach"] = said;
            } else if no_reach {
                remove(&mut devices, "reach");
            }
            devices["on"] = json!(true);
            helper.set(devices, revision, json)
        }
        Device::Off { json } => {
            let (mut devices, revision) = helper.get()?;
            devices["on"] = json!(false);
            helper.set(devices, revision, json)
        }
    }
}

/// The only calls the command makes.
enum Method {
    Get,
    Add { name: String, everything: bool },
    Renew { id: String },
    Set { devices: Value, base: Value },
}

impl Method {
    fn name(&self) -> &'static str {
        match self {
            Method::Get => "devices.get",
            Method::Add { .. } => "devices.add",
            Method::Renew { .. } => "devices.renew",
            Method::Set { .. } => "devices.set",
        }
    }

    fn params(self) -> Value {
        match self {
            Method::Get => json!({}),
            Method::Add { name, everything } => {
                let mut params = json!({ "name": name });
                if everything {
                    params["everything"] = json!(true);
                }
                params
            }
            Method::Renew { id } => json!({ "id": id }),
            Method::Set { devices, base } => json!({ "devices": devices, "baseRevision": base }),
        }
    }
}

/// The core helper this command started, whose standard input it owns.
struct Helper {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    next: u64,
}

impl Helper {
    /// `artidir core --stdio`, over machine state's sources, as the
    /// desktop app starts it; what it says on standard error is the
    /// command's.
    fn start() -> Result<Helper, Failure> {
        let program = std::env::current_exe()
            .map_err(|e| Failure::Internal(format!("cannot find its own program: {e}"), None))?;
        let mut child = Command::new(program)
            .args(["core", "--stdio"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| Failure::Internal(format!("cannot start the core helper: {e}"), None))?;
        let input = child.stdin.take();
        let output = child.stdout.take().map(BufReader::new);
        match (input, output) {
            (Some(input), Some(output)) => Ok(Helper {
                child,
                input: Some(input),
                output,
                next: 1,
            }),
            _ => Err(Failure::Internal(
                "the core helper has no channel".to_owned(),
                None,
            )),
        }
    }

    /// Calls `method` as the shell: its result, or its refusal.
    fn call(&mut self, method: Method) -> Result<Value, Failure> {
        let id = self.next;
        self.next += 1;
        let name = method.name();
        let line = json!({
            "as": "shell",
            "msg": { "jsonrpc": "2.0", "id": id, "method": name, "params": method.params() },
        });
        let lost =
            || Failure::Internal("the core helper ended before it answered".to_owned(), None);
        let input = self.input.as_mut().ok_or_else(lost)?;
        writeln!(input, "{line}")
            .and_then(|()| input.flush())
            .map_err(|_| lost())?;
        loop {
            let mut reply = String::new();
            if self.output.read_line(&mut reply).map_err(|_| lost())? == 0 {
                return Err(lost());
            }
            let Ok(reply) = serde_json::from_str::<Value>(&reply) else {
                continue;
            };
            // Notifications, and anything not addressed to this call, are
            // passed over.
            if reply["to"] != "shell" || reply["msg"]["id"] != id {
                continue;
            }
            let msg = &reply["msg"];
            if let Some(error) = msg.get("error") {
                return Err(Failure::Refused(error["data"].clone()));
            }
            return Ok(msg["result"].clone());
        }
    }

    /// The record as `devices.get` shows it, and its revision.
    fn get(&mut self) -> Result<(Value, Value), Failure> {
        let got = self.call(Method::Get)?;
        Ok((got["devices"].clone(), got["revision"].clone()))
    }

    /// Removes the device `id`, reading the record again before each try,
    /// so a change made meanwhile is kept: whether it is gone.
    fn forget(&mut self, id: &str) -> bool {
        for _ in 0..3 {
            let Ok((mut devices, revision)) = self.get() else {
                return false;
            };
            let Some(list) = devices["devices"].as_array_mut() else {
                return false;
            };
            if !list.iter().any(|d| d["id"] == id) {
                return true;
            }
            list.retain(|d| d["id"] != id);
            match self.call(Method::Set {
                devices,
                base: revision,
            }) {
                Ok(_) => return true,
                Err(Failure::Refused(data)) if data["reason"] == "conflict" => {}
                Err(_) => return false,
            }
        }
        false
    }

    /// Writes the record over the revision it was read at, and shows it.
    fn set(&mut self, devices: Value, base: Value, json: bool) -> Result<String, Failure> {
        let set = self.call(Method::Set { devices, base })?;
        Ok(shown(&set["devices"], Some(&set["revision"]), json))
    }
}

impl Drop for Helper {
    /// Closes the helper's input, so it ends, and waits for it.
    fn drop(&mut self) {
        drop(self.input.take());
        let _ = self.child.wait();
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn remove(value: &mut Value, key: &str) {
    if let Some(fields) = value.as_object_mut() {
        fields.remove(key);
    }
}

/// Where the device `id` is in the record.
fn position(devices: &Value, id: &str) -> Result<usize, Failure> {
    devices["devices"]
        .as_array()
        .and_then(|list| list.iter().position(|d| d["id"] == id))
        .ok_or_else(|| Failure::Internal(format!("the device {id} is not in the record"), None))
}

/// Where the device the user named is: by its id, or by a name only one
/// device has.
fn named(devices: &Value, given: &str) -> Result<usize, Failure> {
    let list = devices["devices"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if let Some(at) = list.iter().position(|d| d["id"] == given) {
        return Ok(at);
    }
    let by_name: Vec<usize> = list
        .iter()
        .enumerate()
        .filter(|(_, d)| d["name"] == given)
        .map(|(at, _)| at)
        .collect();
    match by_name.as_slice() {
        [at] => Ok(*at),
        [] => Err(Failure::Decided {
            data: json!({ "reason": "not_found" }),
            line: format!("not_found: no device has the id or the name {given:?}"),
            hint: Some("artidir device list lists the devices."),
        }),
        _ => Err(Failure::Usage(format!(
            "{} devices are named {given:?}: name one by its id (artidir device list)",
            by_name.len()
        ))),
    }
}

/// The record as `list` prints it: with `json`, `{ reportVersion, devices,
/// revision }`; otherwise the listener, then a line per device, its name
/// and its apps shown as `spec/cli.md` §2 shows a name.
fn shown(devices: &Value, revision: Option<&Value>, json: bool) -> String {
    if json {
        return pretty(&json!({
            "reportVersion": REPORT_VERSION,
            "devices": devices,
            "revision": revision.cloned().unwrap_or(Value::Null),
        }));
    }
    let mut out = String::new();
    let on = devices["on"].as_bool().unwrap_or(false);
    let port = devices["port"].as_u64();
    out.push_str(&match (on, port) {
        (true, Some(port)) => format!("listener: on, at 127.0.0.1:{port}"),
        (true, None) => "listener: on, with no port: it serves nothing".to_owned(),
        (false, Some(port)) => format!("listener: off (port {port})"),
        (false, None) => "listener: off".to_owned(),
    });
    if let Some(host) = devices["reach"]["host"].as_str() {
        match devices["reach"]["port"].as_u64() {
            Some(port) => out.push_str(&format!("; devices reach it as {host}, port {port}")),
            None => out.push_str(&format!("; devices reach it as {host}")),
        }
    }
    out.push('\n');
    let list = devices["devices"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if list.is_empty() {
        out.push_str("no devices\n");
    }
    for device in list {
        let mut may: Vec<String> = device["apps"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|app| escaped(app).into_owned())
            .collect();
        if device["documents"] == true {
            may.push("documents".to_owned());
        }
        let may = if device["everything"] == true {
            "everything a device may hold".to_owned()
        } else if may.is_empty() {
            "reads only".to_owned()
        } else {
            format!("writes {}", may.join(", "))
        };
        out.push_str(&format!(
            "{}  {}  {may}\n",
            text(&device["id"]),
            escaped(&text(&device["name"]))
        ));
    }
    out
}

/// The secret a device was just given, once, with the link that pairs
/// when the record says how devices reach this machine: `given` is what
/// `devices.add` or `devices.renew` returned.
fn secret_shown(devices: &Value, given: &Value, json: bool) -> String {
    let (id, secret) = (text(&given["id"]), text(&given["secret"]));
    let name = devices["devices"]
        .as_array()
        .and_then(|list| list.iter().find(|d| d["id"] == id))
        .map(|d| text(&d["name"]))
        .unwrap_or_default();
    let link = link(devices, &name, &secret, &text(&given["key"]));
    if json {
        let mut out = json!({
            "reportVersion": REPORT_VERSION,
            "id": id,
            "name": name,
            "secret": secret,
        });
        if let Some(link) = &link {
            out["link"] = json!(link);
        }
        return pretty(&out);
    }
    let mut out = format!(
        "{id}  {}\nsecret: {secret}\nIt is shown this once and kept nowhere: whoever holds it reaches this machine as this device.\n",
        escaped(&name)
    );
    match &link {
        Some(link) => out.push_str(&format!("link: {link}\n")),
        None => out.push_str(
            "No link: the record does not say how devices reach this machine (artidir device on --reach <host>).\n",
        ),
    }
    out
}

/// The link that pairs (`spec/cli.md` §5.1), from what the record says:
/// `reach`'s host, and its port, else the listener's. None without both.
/// No network interface is read.
pub fn link(devices: &Value, name: &str, secret: &str, key: &str) -> Option<String> {
    let host = devices["reach"]["host"].as_str()?;
    let port = devices["reach"]["port"]
        .as_u64()
        .or_else(|| devices["port"].as_u64())?;
    Some(format!(
        "artidir://pair?name={}&host={}&port={port}&secret={}&key={}",
        encoded(name),
        encoded(host),
        encoded(secret),
        encoded(key)
    ))
}

/// Every byte but `A–Z a–z 0–9 - . _ ~` percent-encoded.
fn encoded(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_link_is_the_one_the_spec_shows() {
        let secret = "0123456789abcdef".repeat(4);
        let key = "fedcba9876543210".repeat(4);
        let devices = json!({"version": 1, "on": true, "port": 7790,
            "reach": {"host": "fd7a:115c:a1e0::1", "port": 443}, "devices": []});
        assert_eq!(
            link(&devices, "هاتف", &secret, &key).unwrap(),
            format!(
                "artidir://pair?name=%D9%87%D8%A7%D8%AA%D9%81&host=fd7a%3A115c%3Aa1e0%3A%3A1&port=443&secret={secret}&key={key}"
            )
        );
        let own_port = json!({"on": true, "port": 7790, "reach": {"host": "box"}});
        assert_eq!(
            link(&own_port, "a b", "s", "k").unwrap(),
            "artidir://pair?name=a%20b&host=box&port=7790&secret=s&key=k"
        );
        assert_eq!(link(&json!({"port": 7790}), "a", "s", "k"), None);
        assert_eq!(
            link(&json!({"reach": {"host": "box"}}), "a", "s", "k"),
            None
        );
    }
}
