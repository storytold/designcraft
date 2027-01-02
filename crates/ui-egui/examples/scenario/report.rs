//! The report: `index.md`, `index.html` and the contact sheet `contact.html`.

use crate::format::Scenario;
use crate::run::{Outcome, Status};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

pub struct Entry<'a> {
    pub s: &'a Scenario,
    pub o: Outcome,
}

const ORDER: [Status; 4] = [Status::Failed, Status::Person, Status::NotScriptable, Status::Met];

#[derive(Default)]
struct Counts {
    met: usize,
    failed: usize,
    not_scriptable: usize,
    person: usize,
}

impl Counts {
    fn add(&mut self, s: Status) {
        match s {
            Status::Met => self.met += 1,
            Status::Failed => self.failed += 1,
            Status::NotScriptable => self.not_scriptable += 1,
            Status::Person => self.person += 1,
        }
    }

    fn line(&self) -> String {
        format!("{} met, {} failed, {} not scriptable, {} person", self.met, self.failed, self.not_scriptable, self.person)
    }
}

fn counts<'a>(entries: impl Iterator<Item = &'a Entry<'a>>) -> (Counts, BTreeMap<String, Counts>) {
    let mut all = Counts::default();
    let mut per = BTreeMap::<String, Counts>::new();
    for e in entries {
        all.add(e.o.status);
        per.entry(e.s.package()).or_default().add(e.o.status);
    }
    (all, per)
}

pub struct Meta<'a> {
    pub driver: &'a str,
    pub commit: &'a str,
}

pub fn write(out: &Path, entries: &[Entry<'_>], meta: &Meta<'_>) -> std::io::Result<()> {
    std::fs::write(out.join("index.md"), markdown(entries, meta))?;
    std::fs::write(out.join("index.html"), html(entries, meta))?;
    std::fs::write(out.join("contact.html"), contact(entries, meta))
}

/// One line for the terminal.
pub fn summary(entries: &[Entry<'_>]) -> String {
    counts(entries.iter()).0.line()
}

fn markdown(entries: &[Entry<'_>], meta: &Meta<'_>) -> String {
    let (all, per) = counts(entries.iter());
    let mut m = String::new();
    let _ = writeln!(m, "# Scenario report\n");
    let _ = writeln!(m, "Driver: {}. Commit: {}.\n", meta.driver, meta.commit);
    let _ = writeln!(m, "**{}**\n", all.line());
    let _ = writeln!(m, "## Packages\n");
    for (pkg, c) in &per {
        let _ = writeln!(m, "- {pkg}: {}", c.line());
    }
    let _ = writeln!(m, "\n## Scenarios\n");
    for e in entries {
        let _ = writeln!(m, "- {} **{}**: {}{}", e.s.id, e.o.status.label(), e.s.title, tags(e.s));
    }
    let failed: Vec<_> = entries.iter().filter(|e| e.o.status == Status::Failed).collect();
    if !failed.is_empty() {
        let _ = writeln!(m, "\n## Failures\n");
        for e in failed {
            let _ = writeln!(m, "### {} ({})\n", e.s.id, e.s.package());
            let _ = writeln!(m, "{}\n", e.s.title);
            if let Some(f) = &e.o.failure {
                let _ = writeln!(m, "- At: {}", f.at);
                if !f.step.is_empty() {
                    let _ = writeln!(m, "- Step: `{}`", f.step.replace('`', "'"));
                }
                let _ = writeln!(m, "- Expected: {}", f.expected);
                let _ = writeln!(m, "- Actual: {}", f.actual);
                if let Some(d) = &f.dump {
                    let _ = writeln!(m, "- Whole result: [{d}]({d})");
                }
            }
            if let Some(shot) = &e.o.final_shot {
                let _ = writeln!(m, "\n![{} final]({shot})", e.s.id);
            }
            let _ = writeln!(m);
        }
    }
    let ns: Vec<_> = entries.iter().filter(|e| e.o.status == Status::NotScriptable).collect();
    if !ns.is_empty() {
        let _ = writeln!(m, "\n## Not scriptable\n");
        for e in ns {
            let _ = writeln!(m, "- {}: {}", e.s.id, e.o.reason.as_deref().unwrap_or(""));
        }
    }
    let person: Vec<_> = entries.iter().filter(|e| e.o.shots.iter().any(|s| s.person.is_some())).collect();
    if !person.is_empty() {
        let _ = writeln!(m, "\n## For the owner to look at\n");
        for e in person {
            for s in e.o.shots.iter().filter(|s| s.person.is_some()) {
                let _ = writeln!(m, "- {} ({}): {} [screenshot]({})", e.s.id, s.label, s.person.as_deref().unwrap_or(""), s.file);
            }
        }
    }
    let live: Vec<_> = entries.iter().filter(|e| e.s.differs_live.is_some()).collect();
    if !live.is_empty() {
        let _ = writeln!(m, "\n## May differ in a live window\n");
        for e in live {
            let _ = writeln!(m, "- {}: {}", e.s.id, e.s.differs_live.as_deref().unwrap_or(""));
        }
    }
    let later: Vec<_> = entries.iter().filter(|e| e.s.differs_later.is_some()).collect();
    if !later.is_empty() {
        let _ = writeln!(m, "\n## Expected to change later\n");
        for e in later {
            let _ = writeln!(m, "- {}: {}", e.s.id, e.s.differs_later.as_deref().unwrap_or(""));
        }
    }
    let notes: Vec<_> = entries.iter().filter(|e| !e.o.notes.is_empty()).collect();
    if !notes.is_empty() {
        let _ = writeln!(m, "\n## Runner notes\n");
        for e in notes {
            for n in &e.o.notes {
                let _ = writeln!(m, "- {}: {n}", e.s.id);
            }
        }
    }
    m
}

/// Features, how the result is observed and the file, after a scenario's title.
fn tags(s: &Scenario) -> String {
    let mut t = String::new();
    if !s.features.is_empty() {
        let _ = write!(t, " · {}", s.features.join(", "));
    }
    if !s.observed_by.is_empty() {
        let _ = write!(t, " · observed by {}", s.observed_by.join(", "));
    }
    if s.differs_later.is_some() {
        t.push_str(" · expected to change later");
    }
    if let Some(name) = s.file.file_name() {
        let _ = write!(t, " · {}", name.to_string_lossy());
    }
    t
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

const STYLE: &str = "body{font:15px/1.45 system-ui,sans-serif;margin:0 auto;max-width:60rem;padding:0.8rem;color:#1b1b1b;background:#fafafa}\
h1{font-size:1.3rem}h2{font-size:1.1rem;margin-top:1.6rem}h3{font-size:1rem}\
ul{padding-left:1.1rem}li{margin:0.2rem 0}code{font-size:0.85em;word-break:break-all;background:#eee;padding:0 0.2em}\
.failed{color:#a40000;font-weight:600}.met{color:#1d6b1d}.person{color:#7a4b00;font-weight:600}.ns{color:#555}\
.fail{border-left:4px solid #a40000;padding-left:0.6rem;margin:1rem 0}\
img{max-width:100%;height:auto;border:1px solid #ccc}\
.sheet{display:grid;grid-template-columns:repeat(auto-fill,minmax(15rem,1fr));gap:0.8rem}\
.card{background:#fff;border:1px solid #ddd;padding:0.4rem}.card.failed-card{border:2px solid #a40000}.card.person-card{border:2px solid #b37400}\
.card p{margin:0.2rem 0;font-size:0.85rem}";

fn class(s: Status) -> &'static str {
    match s {
        Status::Met => "met",
        Status::Failed => "failed",
        Status::NotScriptable => "ns",
        Status::Person => "person",
    }
}

fn head(title: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
<title>{}</title><style>{STYLE}</style></head><body>",
        esc(title)
    )
}

fn html(entries: &[Entry<'_>], meta: &Meta<'_>) -> String {
    let (all, per) = counts(entries.iter());
    let mut h = head("Scenario report");
    let _ = write!(h, "<h1>Scenario report</h1><p>Driver: {}. Commit: {}.</p>", esc(meta.driver), esc(meta.commit));
    let _ = write!(h, "<p><strong>{}</strong> · <a href=\"contact.html\">contact sheet</a></p>", esc(&all.line()));
    let _ = write!(h, "<h2>Packages</h2><ul>");
    for (pkg, c) in &per {
        let _ = write!(h, "<li>{}: {}</li>", esc(pkg), esc(&c.line()));
    }
    let _ = write!(h, "</ul><h2>Scenarios</h2><ul>");
    for e in entries {
        let anchor = if e.o.status == Status::Failed { format!("<a href=\"#{}\">{}</a>", esc(&e.s.id), esc(&e.s.id)) } else { esc(&e.s.id) };
        let _ = write!(
            h,
            "<li>{anchor} <span class=\"{}\">{}</span>: {}<small>{}</small></li>",
            class(e.o.status),
            e.o.status.label(),
            esc(&e.s.title),
            esc(&tags(e.s))
        );
    }
    let _ = write!(h, "</ul>");
    let failed: Vec<_> = entries.iter().filter(|e| e.o.status == Status::Failed).collect();
    if !failed.is_empty() {
        let _ = write!(h, "<h2>Failures</h2>");
        for e in failed {
            let _ = write!(
                h,
                "<div class=\"fail\" id=\"{}\"><h3>{} <small>({})</small></h3><p>{}</p><ul>",
                esc(&e.s.id),
                esc(&e.s.id),
                esc(&e.s.package()),
                esc(&e.s.title)
            );
            if let Some(f) = &e.o.failure {
                let _ = write!(h, "<li>At: {}</li>", esc(&f.at));
                if !f.step.is_empty() {
                    let _ = write!(h, "<li>Step: <code>{}</code></li>", esc(&f.step));
                }
                let _ = write!(h, "<li>Expected: {}</li><li>Actual: {}</li>", esc(&f.expected), esc(&f.actual));
                if let Some(d) = &f.dump {
                    let _ = write!(h, "<li><a href=\"{0}\">whole result</a></li>", esc(d));
                }
            }
            let _ = write!(h, "</ul>");
            if let Some(shot) = &e.o.final_shot {
                let _ = write!(h, "<a href=\"{0}\"><img loading=\"lazy\" src=\"{0}\" alt=\"{1}: window at the end\"></a>", esc(shot), esc(&e.s.id));
            }
            let _ = write!(h, "</div>");
        }
    }
    let ns: Vec<_> = entries.iter().filter(|e| e.o.status == Status::NotScriptable).collect();
    if !ns.is_empty() {
        let _ = write!(h, "<h2>Not scriptable</h2><ul>");
        for e in ns {
            let _ = write!(h, "<li>{}: {}</li>", esc(&e.s.id), esc(e.o.reason.as_deref().unwrap_or("")));
        }
        let _ = write!(h, "</ul>");
    }
    let person: Vec<_> = entries.iter().filter(|e| e.o.shots.iter().any(|s| s.person.is_some())).collect();
    if !person.is_empty() {
        let _ = write!(h, "<h2>For the owner to look at</h2><ul>");
        for e in person {
            for s in e.o.shots.iter().filter(|s| s.person.is_some()) {
                let _ =
                    write!(h, "<li>{}: {} <a href=\"{}\">screenshot</a></li>", esc(&e.s.id), esc(s.person.as_deref().unwrap_or("")), esc(&s.file));
            }
        }
        let _ = write!(h, "</ul>");
    }
    let live: Vec<_> = entries.iter().filter(|e| e.s.differs_live.is_some()).collect();
    if !live.is_empty() {
        let _ = write!(h, "<h2>May differ in a live window</h2><ul>");
        for e in live {
            let _ = write!(h, "<li>{}: {}</li>", esc(&e.s.id), esc(e.s.differs_live.as_deref().unwrap_or("")));
        }
        let _ = write!(h, "</ul>");
    }
    let later: Vec<_> = entries.iter().filter(|e| e.s.differs_later.is_some()).collect();
    if !later.is_empty() {
        let _ = write!(h, "<h2>Expected to change later</h2><ul>");
        for e in later {
            let _ = write!(h, "<li>{}: {}</li>", esc(&e.s.id), esc(e.s.differs_later.as_deref().unwrap_or("")));
        }
        let _ = write!(h, "</ul>");
    }
    h.push_str("</body></html>\n");
    h
}

fn contact(entries: &[Entry<'_>], meta: &Meta<'_>) -> String {
    let mut h = head("Contact sheet");
    let _ = write!(h, "<h1>Contact sheet</h1><p>{} · {} · <a href=\"index.html\">report</a></p>", esc(meta.commit), esc(&summary(entries)));
    let mut sorted: Vec<&Entry<'_>> = entries.iter().collect();
    sorted.sort_by_key(|e| (ORDER.iter().position(|s| *s == e.o.status), e.s.id.clone()));
    let _ = write!(h, "<div class=\"sheet\">");
    for e in sorted {
        let card = match e.o.status {
            Status::Failed => " failed-card",
            Status::Person => " person-card",
            _ => "",
        };
        let _ = write!(h, "<div class=\"card{card}\">");
        let _ = write!(h, "<p><strong>{}</strong> <span class=\"{}\">{}</span></p>", esc(&e.s.id), class(e.o.status), e.o.status.label());
        let _ = write!(h, "<p>{}</p>", esc(&e.s.title));
        match &e.o.final_shot {
            Some(shot) => {
                let _ = write!(h, "<a href=\"{0}\"><img loading=\"lazy\" src=\"{0}\" alt=\"{1}: window at the end\"></a>", esc(shot), esc(&e.s.id));
            }
            None => {
                let why = e.o.reason.as_deref().unwrap_or("no screenshot");
                let _ = write!(h, "<p class=\"ns\">{}</p>", esc(why));
            }
        }
        if let Some(f) = &e.o.failure {
            let _ = write!(h, "<p class=\"failed\">{}: expected {}; got {}</p>", esc(&f.at), esc(&f.expected), esc(&f.actual));
        }
        for s in e.o.shots.iter().filter(|s| s.person.is_some()) {
            let _ = write!(h, "<p class=\"person\">Look: {} <a href=\"{}\">shot</a></p>", esc(s.person.as_deref().unwrap_or("")), esc(&s.file));
        }
        let _ = write!(h, "</div>");
    }
    h.push_str("</div></body></html>\n");
    h
}
