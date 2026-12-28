//! A browser tab for reddont's own scripts, in QuickJS. tab/dom.js stands in for
//! the page and tab/web.js for the rest of the browser.
use crate::support::pairs;
use crate::web::Reply;
use rquickjs::context::EvalOptions;
use rquickjs::{CatchResultExt, Context, Ctx, Function, Runtime};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Where a coverage run (dev/test-coverage) keeps copies of the scripts that count
/// their lines. The lines that ran are added to HITS there.
const COUNTING_SCRIPTS: &str = "REDDONT_TEST_SCRIPTS";
const HITS: &str = "hits";

pub struct Tab {
    context: Context,
    /// The lines that ran, as "file:line", in a coverage run.
    hits: Arc<Mutex<BTreeSet<String>>>,
}

/// A request a script sent.
#[derive(Debug)]
pub struct Sent {
    pub url: String,
    pub method: String,
    pub headers: Value,
    pub body: Option<String>,
    /// What a script wants done with redirects.
    pub redirect: String,
}

impl Sent {
    /// The form it posts.
    pub fn fields(&self) -> BTreeMap<String, String> {
        pairs(self.body.as_deref().unwrap_or_default())
    }
}

/// Text as JavaScript writes it.
pub fn js(text: &str) -> String {
    json!(text).to_string()
}

fn parse_url(address: String, base: Option<String>) -> rquickjs::Result<String> {
    let base = base.map(|base| url::Url::parse(&base).unwrap());
    let url = url::Url::options().base_url(base.as_ref()).parse(&address);
    let url = url.map_err(|error| rquickjs::Error::new_from_js_message("string", "URL", error.to_string()))?;
    let parts = json!({
        "href": url.as_str(),
        "origin": url.origin().ascii_serialization(),
        "protocol": format!("{}:", url.scheme()),
        "pathname": url.path(),
    });
    Ok(parts.to_string())
}

impl Tab {
    /// Opens a page with this in its body.
    pub fn open(html: &str) -> Tab {
        let context = Context::full(&Runtime::new().unwrap()).unwrap();
        let tab = Tab { context, hits: Arc::default() };
        let hits = tab.hits.clone();
        tab.context.with(|ctx| {
            let encode = |text: String| form_urlencoded::byte_serialize(text.as_bytes()).collect::<String>();
            let hit = move |line: String| {
                hits.lock().unwrap().insert(line);
            };
            let globals = ctx.globals();
            globals.set("parseUrl", Function::new(ctx.clone(), parse_url)).unwrap();
            globals.set("encodeField", Function::new(ctx.clone(), encode)).unwrap();
            globals.set("__hit", Function::new(ctx.clone(), hit)).unwrap();
        });
        tab.run(include_str!("tab/dom.js"));
        tab.run(include_str!("tab/web.js"));
        tab.run(&format!("document = new Document({});", js(html)));
        tab
    }

    /// Loads one of reddont's scripts, by its path under src.
    pub fn load(&self, script: &str) {
        let counting = std::env::var_os(COUNTING_SCRIPTS).map(|folder| PathBuf::from(folder).join(script));
        let file = counting.filter(|file| file.exists());
        let file = file.unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src").join(script));
        self.run(&std::fs::read_to_string(file).unwrap());
    }

    fn with<T>(&self, work: impl FnOnce(&Ctx) -> T) -> T {
        self.context.with(|ctx| work(&ctx))
    }

    /// Runs a script as a page's <script> does, and then what it left waiting.
    #[track_caller]
    pub fn run(&self, code: &str) {
        let mut options = EvalOptions::default();
        options.strict = false;
        let ran = self
            .with(|ctx| ctx.eval_with_options::<(), _>(code, options).catch(ctx).map_err(|error| error.to_string()));
        ran.unwrap_or_else(|error| panic!("{error}"));
        self.finish_jobs();
    }

    fn finish_jobs(&self) {
        self.with(|ctx| ctx.drain_jobs()).expect("the scripts' promises settle");
    }

    /// The value of an expression, once it and everything under way is done, or
    /// the message of what it throws.
    #[track_caller]
    pub fn attempt(&self, expression: &str) -> Result<Value, String> {
        self.run(&format!(
            "globalThis.outcome = null; (async () => ({expression}))().then(
                (value) => {{ outcome = JSON.stringify([value ?? null, null]); }},
                (error) => {{ outcome = JSON.stringify([null, String(error?.message ?? error)]); }},
            );"
        ));
        let outcome: Option<String> = self.with(|ctx| ctx.globals().get("outcome").unwrap());
        let outcome = outcome.unwrap_or_else(|| panic!("{expression} never settles"));
        match serde_json::from_str::<[Value; 2]>(&outcome).unwrap() {
            [_, Value::String(error)] => Err(error),
            [value, _] => Ok(value),
        }
    }

    #[track_caller]
    pub fn eval(&self, expression: &str) -> Value {
        self.attempt(expression).unwrap_or_else(|error| panic!("{expression}: {error}"))
    }

    /// Sends an event to the one element a selector finds. Returns whether a
    /// script took it over from the browser.
    #[track_caller]
    pub fn dispatch(&self, kind: &str, selector: &str, details: Value) -> bool {
        let event = format!("document.dispatch({}, one({}), {details})", js(kind), js(selector));
        self.eval(&format!("{event}.defaultPrevented")).as_bool().unwrap()
    }

    #[track_caller]
    pub fn click(&self, selector: &str) -> bool {
        self.dispatch("click", selector, json!({}))
    }

    #[track_caller]
    pub fn submit(&self, selector: &str) -> bool {
        self.dispatch("submit", selector, json!({}))
    }

    /// A property of the one element a selector finds.
    #[track_caller]
    pub fn get(&self, selector: &str, property: &str) -> Value {
        self.eval(&format!("one({}).{property}", js(selector)))
    }

    #[track_caller]
    pub fn set(&self, selector: &str, property: &str, value: impl Into<Value>) {
        self.eval(&format!("one({}).{property} = {}", js(selector), value.into()));
    }

    #[track_caller]
    pub fn text(&self, selector: &str) -> String {
        self.get(selector, "textContent").as_str().unwrap().into()
    }

    #[track_caller]
    pub fn attribute(&self, selector: &str, name: &str) -> Option<String> {
        self.get(selector, &format!("getAttribute({})", js(name))).as_str().map(String::from)
    }

    #[track_caller]
    pub fn is_focused(&self, selector: &str) -> bool {
        self.eval(&format!("document.activeElement === one({})", js(selector))) == true
    }

    /// A property of every element a selector finds, in page order.
    #[track_caller]
    pub fn all(&self, selector: &str, property: &str) -> Vec<Value> {
        let found =
            self.eval(&format!("document.querySelectorAll({}).map((element) => element.{property})", js(selector)));
        found.as_array().unwrap().clone()
    }

    #[track_caller]
    pub fn count(&self, selector: &str) -> usize {
        self.all(selector, "localName").len()
    }

    /// Something the tab recorded: its "alerts", "confirms", "visits" or
    /// "reloads".
    pub fn recorded(&self, what: &str) -> Value {
        self.eval(&format!("tab.{what}"))
    }

    pub fn requests(&self) -> Vec<Sent> {
        let sent = self.eval("tab.requests.map(({ sent }) => sent)");
        let text = |value: &Value| value.as_str().map(String::from);
        let sent = sent.as_array().unwrap().iter().map(|sent| Sent {
            url: text(&sent["url"]).unwrap(),
            method: text(&sent["method"]).unwrap(),
            headers: sent["headers"].clone(),
            body: text(&sent["body"]),
            redirect: text(&sent["redirect"]).unwrap(),
        });
        sent.collect()
    }

    /// Answers the first request still waiting.
    #[track_caller]
    pub fn answer(&self, reply: Reply) {
        self.eval(&format!("answer({})", reply.describe()));
    }
}

impl Drop for Tab {
    fn drop(&mut self) {
        let hits: String = self.hits.lock().unwrap().iter().map(|line| format!("{line}\n")).collect();
        if let Some(folder) = std::env::var_os(COUNTING_SCRIPTS).filter(|_| !hits.is_empty()) {
            use std::io::Write;
            let file = std::fs::File::options().append(true).create(true).open(PathBuf::from(folder).join(HITS));
            file.unwrap().write_all(hits.as_bytes()).unwrap();
        }
    }
}
