//! System values are managed through root's existing controller operations.
use crate::{
    Config, Result, author, server,
    sign_in::{Consent, Person, consent},
    user_config,
};
use conduit_loader::Names;
use serde_json::{Value, json};
use std::{
    io::Write,
    path::{Path, PathBuf},
};

const LIST: &str = "management.list.v1";
const INSPECT: &str = "management.inspect.v1";
const WARNING: &str = "A value is not secret: the controller keeps it as configuration, conduit inspect and conduit value list --show show it, and conduit records exports it. A password or token goes on a secret Resource, named by a secret reference (SEC-001), never in a value.";

enum Request<'a> {
    Set(&'a str, Option<&'a str>),
    List(bool),
    Unset(&'a str),
}

impl Request<'_> {
    fn verb(&self) -> &'static str {
        match self {
            Self::Set(..) => "set",
            Self::List(..) => "list",
            Self::Unset(..) => "unset",
        }
    }
}

fn options(args: &[String]) -> Result<(Option<&Path>, Request<'_>)> {
    let mut store = None;
    let mut machine = None;
    let mut show = false;
    let mut words = Vec::new();
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        match arg {
            "--store" if store.is_none() => {
                store = Some(Path::new(
                    args.next()
                        .filter(|arg| !arg.starts_with('-'))
                        .ok_or("--store needs DIR")?,
                ));
            }
            "--machine" if machine.is_none() => {
                machine = Some(
                    args.next()
                        .filter(|arg| !arg.starts_with('-'))
                        .ok_or("--machine needs MACHINE")?,
                );
            }
            "--show" if !show => show = true,
            arg if !arg.starts_with("--") => words.push(arg),
            _ => return Err(format!("unexpected argument {arg:?}")),
        }
    }
    let request = match words.as_slice() {
        ["set", name] if !show => Request::Set(name, machine),
        ["list"] if machine.is_none() => Request::List(show),
        ["unset", name] if machine.is_none() && !show => Request::Unset(name),
        _ => {
            return Err(
                "expected set NAME [--machine MACHINE], list [--show], or unset NAME".into(),
            );
        }
    };
    Ok((store, request))
}

fn valid_name(name: &str) -> bool {
    let [first, rest @ ..] = name.as_bytes() else {
        return false;
    };
    name.len() <= 63
        && first.is_ascii_lowercase()
        && rest
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

pub async fn run(
    args: &[String],
    person: &mut dyn Person,
    terminal: bool,
    output: &mut dyn Write,
) -> i32 {
    let (store, request) = match options(args) {
        Ok(options) => options,
        Err(error) => {
            person.tell(&format!(
                "conduit value: {error}; run conduit value --help for usage"
            ));
            return 2;
        }
    };
    if let Request::Set(name, _) = request {
        if !valid_name(name) {
            person.tell(&format!(
                "conduit value set: {name:?} is not a name.v1; nothing was read or sent"
            ));
            return 2;
        }
        if !terminal {
            person.tell("conduit value set: reads the value from your terminal, and standard input is not a terminal; a new value Resource requires a signed creation proposal and separate root confirmation (PRP-001, ACC-057); nothing was read or sent");
            return 2;
        }
    }
    let verb = request.verb();
    let store = match store {
        Some(store) => store.to_owned(),
        None => match user_config::current().await {
            Ok((file, context)) => {
                person.tell(&format!(
                    "conduit value: using {file:?} for store {:?} at {}",
                    context.store,
                    user_config::escape_line_breaks(&context.url)
                ));
                context.store
            }
            Err(error) => {
                person.tell(&format!(
                    "conduit value {verb}: {error}; start conduitd run or give --store DIR"
                ));
                return 2;
            }
        },
    };
    if !crate::store::initialized(&store) {
        person.tell(&format!(
            "conduit value {verb}: store is not initialized; {} (D-33); nothing was sent",
            crate::initialization_advice(&store)
        ));
        return 2;
    }
    let result = async {
        let url = Config::for_store(&store)?.controller_url;
        let names = conduit_loader::read_file(
            &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../spec/names.yaml"),
        )
        .map_err(|error| error.to_string())?;
        let names = Names::from_node(
            &names
                .first()
                .ok_or("missing spec/names.yaml document")?
                .root,
        )
        .map_err(|error| error.to_string())?;
        let controller = Controller {
            store: &store,
            url,
            names,
        };
        let inventory = controller.inventory().await?;
        match request {
            Request::Set(name, machine) => {
                controller
                    .set(&inventory, name, machine, person, output)
                    .await
            }
            Request::List(show) => controller.list(&inventory, show, person, output).await,
            Request::Unset(name) => controller.unset(&inventory, name, person, output).await,
        }
    }
    .await;
    match result {
        Ok(code) => code,
        Err(error) => {
            person.tell(&format!("conduit value {verb}: {error}"));
            1
        }
    }
}

struct Controller<'a> {
    store: &'a Path,
    url: String,
    names: Names,
}

struct Inventory {
    objects: Vec<Value>,
    tombstones: Vec<Value>,
    routes: Value,
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn entries(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn outputs(reply: &Value) -> &Value {
    &reply["structuredContent"]
}

// LIF-031: root names the object. Pin its identity separately in case the
// name is reused between listing or registration and the next operation.
fn pinned_object(kind: &str, name: &str, id: &str) -> Value {
    json!({"object":{"kind":kind,"name":name},"expectedId":id})
}

fn listed_object(row: &Value) -> Value {
    pinned_object(text(&row["kind"]), text(&row["name"]), text(&row["id"]))
}

fn live(row: &Value) -> bool {
    matches!(row["state"].as_str(), Some("registered" | "ready")) && row["template"] == false
}

fn write_line(writer: &mut dyn Write, line: impl std::fmt::Display) -> Result<()> {
    writeln!(writer, "{line}").map_err(|error| error.to_string())
}

impl Inventory {
    fn resource(&self, name: &str) -> Option<&Value> {
        self.objects
            .iter()
            .find(|row| row["kind"] == "Resource" && row["name"] == name)
    }

    fn machine_name(&self, config: &Value) -> Value {
        let machine = &config["machine"]["id"];
        self.objects
            .iter()
            .find(|row| row["id"] == *machine)
            .map_or(Value::Null, |row| row["name"].clone())
    }
}

struct Observation<'a> {
    object: &'a Value,
    output: Value,
}

impl Observation<'_> {
    fn config(&self) -> &Value {
        &self.output["declared"]["config"]
    }
}

#[derive(Default)]
struct Scan<'a> {
    observed: Vec<Observation<'a>>,
    failed: Vec<(&'a Value, Value)>,
}

impl Scan<'_> {
    fn fills(&self, id: &Value) -> Vec<Value> {
        let mut uses: Vec<_> = self.observed.iter().flat_map(|seen| {
            seen.output["values"].as_object().into_iter().flatten()
                .filter(move |(_, source)| source["id"] == *id)
                .map(|(place, _)| json!({"kind":seen.object["kind"],"name":seen.object["name"],"place":place}))
        }).collect();
        uses.sort_by(|left, right| {
            (
                text(&left["kind"]),
                text(&left["name"]),
                text(&left["place"]),
            )
                .cmp(&(
                    text(&right["kind"]),
                    text(&right["name"]),
                    text(&right["place"]),
                ))
        });
        uses
    }
}

fn fill_names(uses: &[Value]) -> String {
    uses.iter()
        .map(|entry| {
            format!(
                "{}/{} {}",
                text(&entry["kind"]),
                text(&entry["name"]),
                text(&entry["place"])
            )
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn where_machine(machine: &Value) -> String {
    match machine.as_str() {
        Some(name) => format!("tied to Machine {name}"),
        None => "not tied to a Machine".into(),
    }
}

fn refused(person: &mut dyn Person, message: impl AsRef<str>) -> Result<i32> {
    person.tell(message.as_ref());
    Ok(2)
}

impl Controller<'_> {
    async fn call(&self, tool: &str, input: Value) -> Result<Value> {
        server::client(self.store, None, Some(tool), input).await
    }

    async fn inventory(&self) -> Result<Inventory> {
        let reply = self.call(LIST, json!({})).await?;
        author::ensure_success(&reply, LIST)?;
        let view = outputs(&reply);
        Ok(Inventory {
            objects: view["objects"]
                .as_array()
                .ok_or("management.list.v1 returned no objects")?
                .clone(),
            tombstones: view["tombstones"]
                .as_array()
                .ok_or("management.list.v1 returned no tombstones")?
                .clone(),
            routes: author::state(self.store)?,
        })
    }

    async fn inspect(&self, inventory: &Inventory, row: &Value) -> Result<Value> {
        let tool = author::setup_inspection_tool(entries(&inventory.routes["objects"]), row);
        self.call(&tool, listed_object(row)).await
    }

    async fn scan<'a>(&self, inventory: &'a Inventory) -> Result<Scan<'a>> {
        let mut result = Scan::default();
        for row in inventory.objects.iter().filter(|row| live(row)) {
            let reply = self.inspect(inventory, row).await?;
            if author::succeeded(&reply) {
                result.observed.push(Observation {
                    object: row,
                    output: outputs(&reply).clone(),
                });
            } else {
                result.failed.push((row, reply));
            }
        }
        Ok(result)
    }

    fn is_value(&self, output: &Value) -> bool {
        output["declared"]["type"] == format!("{}#value.v1", self.names.core_package)
    }

    async fn set(
        &self,
        inventory: &Inventory,
        name: &str,
        machine: Option<&str>,
        person: &mut dyn Person,
        output: &mut dyn Write,
    ) -> Result<i32> {
        let mut machine_ref = Value::Null;
        let mut named_machine = Value::Null;
        if let Some(machine) = machine {
            let mut machines = Vec::new();
            for row in inventory
                .objects
                .iter()
                .filter(|row| live(row) && row["kind"] == "Machine")
            {
                machines.push(text(&row["name"]));
                if row["name"] == machine {
                    machine_ref = json!({"kind":"Machine","id":row["id"]});
                    named_machine = json!(machine);
                }
            }
            if machine_ref.is_null() {
                machines.sort_unstable();
                return refused(
                    person,
                    format!(
                        "conduit value set: root sees no Machine named {machine:?}; its Machines are [{}]; nothing was read or sent",
                        machines.join(",")
                    ),
                );
            }
        }
        let held = inventory.resource(name);
        let held_view = if let Some(row) = held {
            let reply = self.inspect(inventory, row).await?;
            author::ensure_success(&reply, &format!("inspect.v1 of Resource/{name}"))?;
            let view = outputs(&reply);
            let ty = if row["template"] == true {
                text(&view["declared"]["spec"]["type"])
            } else {
                text(&view["declared"]["type"])
            };
            if ty != format!("{}#value.v1", self.names.core_package) {
                return refused(
                    person,
                    format!(
                        "conduit value set: Resource/{name} exists with Type {ty}, not value.v1; choose another name; nothing was read or sent"
                    ),
                );
            }
            if row["template"] == true {
                return refused(
                    person,
                    format!(
                        "conduit value set: Resource/{name} is a template, not a value object; choose another name; nothing was read or sent"
                    ),
                );
            }
            Some(view.clone())
        } else {
            if let Some(stone) = inventory.tombstones.iter().find(|stone| {
                stone["object"]["kind"] == "Resource" && stone["object"]["name"] == name
            }) {
                let id = text(&stone["id"]);
                let old = text(&stone["object"]["id"]);
                let pool = text(&stone["owner"]["name"]);
                let time = text(&stone["time"]);
                let cause = &stone["cause"];
                let store = shell_quote(&self.store.display().to_string());
                let input = shell_quote(&json!({"id":id}).to_string());
                return refused(
                    person,
                    format!(
                        "conduit value set: Tombstone id={id} of Resource/{name} id={old}, owned by Pool/{pool}, retired at {time} (cause {cause}), holds the name; to reuse the name, lift it as root first: conduit call --store {store} access.lift.v1 {input}, then run conduit value set {name} again; nothing was read or sent"
                    ),
                );
            }
            None
        };
        let held_id = held.map(|row| text(&row["id"]));
        let mut held_machine = Value::Null;
        let mut held_value = Value::Null;
        let mut fills = Vec::new();
        if let Some(view) = &held_view {
            let config = &view["declared"]["config"];
            held_machine = inventory.machine_name(config);
            held_value = config["value"].clone();
            let scan = self.scan(inventory).await?;
            if let Some((object, _)) = scan.failed.first() {
                return Err(format!(
                    "inspect.v1 of {}/{} did not succeed, so fills may be incomplete",
                    text(&object["kind"]),
                    text(&object["name"])
                ));
            }
            fills = scan.fills(&view["id"]);
        }
        person.tell(WARNING);
        if let Some(id) = held_id {
            person.tell(&format!("{name} holds {held_value} ({}) as Resource/{name} id={id} and fills [{}]; each keeps {held_value} until it is replaced (OBJ-010)",where_machine(&held_machine),fill_names(&fills)));
        }
        let answer = match person.ask(&format!("Type the value of {name}, then Enter: ")) {
            Ok(answer) => answer,
            Err(error) => {
                return refused(
                    person,
                    format!("conduit value set: {error}; nothing was sent"),
                );
            }
        };
        let Some(value) = answer else {
            return refused(
                person,
                "conduit value set: no value was read: standard input ended; nothing was sent",
            );
        };
        if value.is_empty() {
            return refused(
                person,
                "conduit value set: the value is empty; nothing was sent",
            );
        }
        if let Some(index) = value.chars().position(char::is_control) {
            return refused(
                person,
                format!(
                    "conduit value set: the value holds a control character at character {}; a value is one line of text; nothing was sent",
                    index + 1
                ),
            );
        }
        let value = json!(value);
        let same = held_view.as_ref().is_some_and(|view| {
            value == held_value && view["declared"]["config"]["machine"] == machine_ref
        });
        // The legacy unfounded fixture has no signer. A live controller must
        // never retire the predecessor before both confirmations are spent.
        if !same && inventory.routes["trust"] != "empty" {
            return refused(
                person,
                "conduit value set: PRP-001 and ACC-057 require a signed creation proposal and separate root value confirmation. Nothing was retired or saved.",
            );
        }
        let replacing = match held_id {
            Some(_) if !same => format!(
                ", replacing {held_value} ({})",
                where_machine(&held_machine)
            ),
            _ => String::new(),
        };
        person.tell(&format!(
            "{name} = {value} ({}){replacing}",
            where_machine(&named_machine)
        ));
        let question = match (held_id, same) {
            (Some(id), true) if held.is_some_and(|row| row["state"] == "ready") => {
                write_line(
                    output,
                    format!(
                        "unchanged Resource/{name} id={id}: the controller holds this value and Machine; nothing was sent"
                    ),
                )?;
                return Ok(0);
            }
            (Some(id), true) => format!(
                "Resource/{name} id={id} holds this value and Machine but is not set up; set it up as root in the controller at {}? [y/N] ",
                self.url
            ),
            (Some(id), false) => format!(
                "Save it as root in the controller at {}? This retires Resource/{name} id={id}, lifts its tombstone and registers the new value. [y/N] ",
                self.url
            ),
            _ => format!("Save it as root in the controller at {}? [y/N] ", self.url),
        };
        let answer = match person.ask(&question) {
            Ok(answer) => answer,
            Err(error) => {
                return refused(
                    person,
                    format!("conduit value set: {error}; nothing was sent"),
                );
            }
        };
        if !matches!(consent(answer.as_deref()), Consent::Open) {
            return refused(
                person,
                "conduit value set: not saved: the answer was not y; nothing was sent",
            );
        }
        let mut arguments = json!({"value":value});
        if !machine_ref.is_null() {
            arguments["on-machine"] = json!({"kind":"Machine","name":named_machine});
        }
        self.save(
            Save {
                name,
                machine: named_machine,
                arguments,
                old: held_id,
                setup_only: same,
            },
            person,
            output,
        )
        .await
    }

    async fn list(
        &self,
        inventory: &Inventory,
        show: bool,
        person: &mut dyn Person,
        output: &mut dyn Write,
    ) -> Result<i32> {
        let scan = self.scan(inventory).await?;
        let mut value_rows = Vec::new();
        for observation in scan
            .observed
            .iter()
            .filter(|seen| self.is_value(&seen.output))
        {
            let row = observation.object;
            let config = observation.config();
            let mut data = json!({"fills":scan.fills(&row["id"]),"id":row["id"],"live":true,"name":row["name"],"machine":inventory.machine_name(config)});
            if show {
                data["value"] = config["value"].clone();
            }
            value_rows.push(data);
        }
        let mut old_ids = std::collections::BTreeSet::new();
        for seen in &scan.observed {
            for source in seen.output["values"]
                .as_object()
                .into_iter()
                .flat_map(|map| map.values())
            {
                let id = text(&source["id"]);
                if !id.is_empty() && !value_rows.iter().any(|row| row["id"] == id) {
                    old_ids.insert(id);
                }
            }
        }
        for id in old_ids {
            // A held source can outlive its Resource. Only the original ID
            // can supply a name for inspection.
            let source = inventory
                .objects
                .iter()
                .find(|row| row["kind"] == "Resource" && row["id"] == id);
            let reply = match source {
                Some(row) => Some(self.call(INSPECT, listed_object(row)).await?),
                None => None,
            };
            let old = reply.as_ref().filter(|r| author::succeeded(r)).map(outputs);
            let mut row = json!({"fills":scan.fills(&json!(id)),"id":id,"live":false,"name":null,"machine":null});
            if let Some(old) = old {
                row["name"] = old["declared"]["name"].clone();
                row["machine"] = inventory.machine_name(&old["declared"]["config"]);
            }
            if show {
                row["value"] = old.map_or(Value::Null, |old| {
                    old["declared"]["config"]["value"].clone()
                });
            }
            value_rows.push(row);
        }
        value_rows.sort_by(|left, right| {
            (left["name"].as_str(), text(&left["id"]))
                .cmp(&(right["name"].as_str(), text(&right["id"])))
        });
        for row in &value_rows {
            write_line(output, row)?;
        }
        for (object, reply) in &scan.failed {
            write_line(output, reply)?;
            person.tell(&format!("conduit value list: inspect.v1 of {}/{} did not succeed, so fills may be incomplete",text(&object["kind"]),text(&object["name"])));
        }
        if value_rows.is_empty() && scan.failed.is_empty() {
            person.tell(
                "conduit value list: root sees no value Resource and no object filled by one",
            );
        }
        Ok(i32::from(!scan.failed.is_empty()))
    }

    async fn unset(
        &self,
        inventory: &Inventory,
        name: &str,
        person: &mut dyn Person,
        output: &mut dyn Write,
    ) -> Result<i32> {
        let missing = || {
            format!(
                "conduit value unset: root sees no value Resource named {name}; conduit value list names those it sees; nothing was sent"
            )
        };
        let Some(row) = inventory.resource(name).filter(|row| live(row)) else {
            return refused(person, missing());
        };
        let reply = self.inspect(inventory, row).await?;
        author::ensure_success(&reply, &format!("inspect.v1 of Resource/{name}"))?;
        if !self.is_value(outputs(&reply)) {
            return refused(person, missing());
        }
        let scan = self.scan(inventory).await?;
        if let Some((object, _)) = scan.failed.first() {
            return Err(format!(
                "inspect.v1 of {}/{} did not succeed, so fills may be incomplete",
                text(&object["kind"]),
                text(&object["name"])
            ));
        }
        let fills = scan.fills(&row["id"]);
        if !fills.is_empty() {
            return refused(
                person,
                format!(
                    "conduit value unset: Resource/{name} fills [{}]; each keeps its value until it is replaced or retired, so a value an object names is not retired; retire or replace each, then unset again; nothing was sent",
                    fill_names(&fills)
                ),
            );
        }
        let tool = "core.retire.v1";
        let target = format!("Resource/{name}");
        if self
            .attempt(output, 1, tool, &target, listed_object(row))
            .await?
            .is_none()
        {
            return Err(format!("1 {tool} did not succeed; nothing more was sent"));
        }
        let id = text(&row["id"]);
        write_line(
            output,
            format!(
                "unset Resource/{name} id={id}: retired; its tombstone holds the name until root lifts it with access.lift.v1; conduit value set {name} then registers it again"
            ),
        )?;
        Ok(0)
    }
}

fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

struct Save<'a> {
    name: &'a str,
    machine: Value,
    arguments: Value,
    old: Option<&'a str>,
    setup_only: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Retire,
    FindTombstone,
    Lift,
    Register,
    Setup,
}

impl Step {
    fn tool(self) -> &'static str {
        match self {
            Self::Retire => "core.retire.v1",
            Self::FindTombstone => LIST,
            Self::Lift => "access.lift.v1",
            Self::Register => "management.register.v1",
            Self::Setup => "core.set-up.v1",
        }
    }
}

impl Controller<'_> {
    async fn attempt(
        &self,
        output: &mut dyn Write,
        number: usize,
        tool: &str,
        target: &str,
        input: Value,
    ) -> Result<Option<Value>> {
        let reply = match self.call(tool, input).await {
            Ok(reply) => reply,
            Err(_) => {
                write_line(output, format!("{number} {tool} {target} outcome=unknown"))?;
                return Ok(None);
            }
        };
        let success = author::succeeded(&reply);
        let outcome = reply["_meta"]
            .as_object()
            .and_then(|meta| {
                meta.iter()
                    .find(|(key, _)| key.ends_with("/outcome") || key.ends_with("/reason"))
                    .and_then(|(_, value)| value.as_str())
            })
            .unwrap_or(if success { "succeeded" } else { "failed" });
        write_line(
            output,
            format!("{number} {tool} {target} outcome={outcome}"),
        )?;
        if success {
            Ok(Some(reply))
        } else {
            write_line(output, &reply)?;
            Ok(None)
        }
    }

    async fn save(
        &self,
        save: Save<'_>,
        person: &mut dyn Person,
        output: &mut dyn Write,
    ) -> Result<i32> {
        use Step::{FindTombstone, Lift, Register, Retire, Setup};
        let steps: &[Step] = if save.setup_only {
            &[Setup]
        } else if save.old.is_some() {
            &[Retire, FindTombstone, Lift, Register, Setup]
        } else {
            &[Register, Setup]
        };
        let name = save.name;
        let mut id = save.old.map(str::to_owned);
        let mut stone = None;
        let mut retired = false;
        let mut lifted = false;
        for (index, step) in steps.iter().copied().enumerate() {
            let n = index + 1;
            let tool = step.tool();
            let target = match step {
                FindTombstone | Lift => format!("Tombstone/{name}"),
                _ => format!("Resource/{name}"),
            };
            let args = match step {
                Retire | Setup => pinned_object(
                    "Resource",
                    name,
                    id.as_deref().ok_or("missing value Resource ID")?,
                ),
                FindTombstone => json!({}),
                Lift => json!({"id":stone}),
                Register => json!({"documents":[{
                    "apiVersion":self.names.api_version,"kind":"Resource","metadata":{"name":name},
                    "from":format!("{}#value",self.names.core_package),"owner":"core","arguments":save.arguments
                }]}),
            };
            let reply = self.attempt(output, n, tool, &target, args).await?;
            let mut failure = "did not succeed".to_owned();
            let succeeded = if let Some(reply) = reply {
                match step {
                    Retire => retired = true,
                    FindTombstone => {
                        stone = entries(&outputs(&reply)["tombstones"])
                            .iter()
                            .find(|tombstone| {
                                tombstone["object"]["kind"] == "Resource"
                                    && tombstone["object"]["id"].as_str() == save.old
                            })
                            .and_then(|tombstone| tombstone["id"].as_str())
                            .map(str::to_owned);
                        if stone.is_none() {
                            failure = format!(
                                "listed no tombstone of Resource/{name} id={}",
                                save.old.unwrap_or("?")
                            );
                        }
                    }
                    Lift => lifted = true,
                    Register => {
                        id = entries(&outputs(&reply)["objects"])
                            .iter()
                            .find(|row| row["kind"] == "Resource" && row["name"] == name)
                            .and_then(|row| row["id"].as_str())
                            .map(str::to_owned);
                        if id.is_none() {
                            failure = format!("returned no ID for Resource/{name}");
                        }
                    }
                    Setup => {}
                }
                (step != FindTombstone || stone.is_some()) && (step != Register || id.is_some())
            } else {
                false
            };
            if !succeeded {
                if n < steps.len() {
                    write_line(output, format!("not sent {}..{}", n + 1, steps.len()))?;
                }
                let ending = if step == Setup {
                    format!(
                        "; Resource/{name} id={} is registered but not set up; conduit value set {name} again sets it up",
                        id.as_deref().unwrap_or("?")
                    )
                } else if retired {
                    let recovery = if lifted {
                        format!("conduit value set {name} again registers it")
                    } else {
                        format!(
                            "check management.list.v1 for its tombstone and lift it as root with access.lift.v1 before running conduit value set {name} again"
                        )
                    };
                    format!(
                        "; Resource/{name} id={} is retired and its new value is not registered; objects keep what they hold; {recovery}",
                        save.old.unwrap_or("?")
                    )
                } else {
                    String::new()
                };
                person.tell(&format!(
                    "conduit value set: {n} {tool} {failure}; nothing more was sent{ending}"
                ));
                return Ok(1);
            }
        }
        let id = id.ok_or("register.v1 returned no ID for the value")?;
        write_line(
            output,
            format!(
                "saved Resource/{name} id={id} machine={}",
                save.machine.as_str().unwrap_or("-")
            ),
        )?;
        Ok(0)
    }
}

#[cfg(test)]
#[tokio::test]
async fn creation_live_value_set_stops_before_unsigned_save_or_retirement() {
    #[derive(Default)]
    struct Input(Vec<String>);
    impl Person for Input {
        fn ask(&mut self, prompt: &str) -> Result<Option<String>> {
            assert!(prompt.starts_with("Type the value"));
            Ok(Some("example".into()))
        }
        fn tell(&mut self, line: &str) {
            self.0.push(line.into());
        }
        fn open(&mut self, _: &str) -> Result<()> {
            panic!("setting a value needs no browser")
        }
    }
    let directory = tempfile::tempdir().unwrap();
    let controller = Controller {
        store: directory.path(),
        url: String::new(),
        names: Names {
            core_package: "github.com/shrav-k/conduit/core".into(),
            api_version: "github.com/shrav-k/conduit/v0".into(),
        },
    };
    let inventory = Inventory {
        objects: vec![],
        tombstones: vec![],
        routes: json!({"trust":{"active":{}}}),
    };
    let mut person = Input::default();
    assert_eq!(
        controller
            .set(&inventory, "setting", None, &mut person, &mut vec![])
            .await
            .unwrap(),
        2
    );
    let reason = person.0.last().unwrap();
    assert!(reason.contains("PRP-001") && reason.contains("ACC-057"));
    assert!(!reason.contains("example"));
}
