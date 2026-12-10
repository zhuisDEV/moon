//! A self-contained reader: local fragment links and escaped text only.
use super::*;
use crate::chunking::sha256_hex;
use std::io::BufRead;

fn escape(v: &str) -> String {
    v.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn display(out: &mut impl Write, value: &Value, ids: &BTreeSet<String>) -> Result<()> {
    match value {
        Value::Object(obj) => {
            write!(out, "<dl>")?;
            for (k, v) in obj {
                write!(out, "<dt>{}</dt><dd>", escape(k))?;
                display(out, v, ids)?;
                write!(out, "</dd>")?;
            }
            write!(out, "</dl>")?;
        }
        Value::Array(items) => {
            write!(out, "<ul>")?;
            for v in items {
                write!(out, "<li>")?;
                display(out, v, ids)?;
                write!(out, "</li>")?;
            }
            write!(out, "</ul>")?;
        }
        Value::String(s) if ids.contains(s) => {
            write!(out, "<a href='#r{}'>{}</a>", sha256_hex(s), escape(s))?
        }
        Value::String(s) => write!(out, "<span>{}</span>", escape(s))?,
        v => write!(out, "{}", escape(&v.to_string()))?,
    }
    Ok(())
}

pub(super) fn write(dir: &Path, scope: &str, at: i64, inventory: &Inventory) -> Result<()> {
    let mut out = BufWriter::new(File::create_new(dir.join(INDEX))?);
    let date = chrono::DateTime::from_timestamp_millis(at)
        .context("invalid audit time")?
        .to_rfc3339();
    write!(out,"<!doctype html><html lang='en-AU'><meta charset='utf-8'><meta name='viewport' content='width=device-width,initial-scale=1'><meta http-equiv='Content-Security-Policy' content=\"default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'\"><title>Moon vault audit</title><style>
body{{margin:2rem auto;padding:0 1rem;max-width:65rem;font:16px/1.5 system-ui,sans-serif;color:#202633;background:white;overflow-wrap:anywhere}}a{{color:#164d84}}nav a{{margin-right:1rem}}article{{border-top:1px solid #ccc;padding:.65rem 0}}dt{{font-weight:600}}dd{{margin:0 0 .45rem 1.2rem}}span{{white-space:pre-wrap}}code{{font-size:.88em}}:target{{outline:2px solid #a56718}}
</style><main><h1>Moon vault audit</h1><p>Scope <strong>{}</strong> · {} · {} records</p>
<p>Open a record and follow its linked identifiers to inspect its original wording, previous revision or review. Use your browser’s Find command to locate a phrase or identifier.</p><nav>",escape(scope),date,inventory.ids.len())?;
    let groups = [
        "Memories and evidence",
        "Sources and topics",
        "Changes and reviews",
    ];
    for (i, title) in groups.iter().enumerate() {
        write!(out, "<a href='#g{i}'>{title}</a>")?;
    }
    write!(out, "</nav><p>{}</p>", escape(OMISSIONS))?;
    for (i, file) in DATA_FILES.iter().enumerate() {
        write!(out, "<section id='g{i}'><h2>{}</h2>", groups[i])?;
        let mut lines = BufReader::new(File::open(dir.join(file))?)
            .lines()
            .peekable();
        if lines.peek().is_none() {
            write!(out, "<p>No records in this section.</p>")?;
        }
        for line in lines {
            let mut row: Value = serde_json::from_str(&line?)?;
            let obj = row.as_object_mut().context("invalid audit record")?;
            let id = obj.remove("id").context("missing audit id")?;
            let id = id.as_str().context("invalid audit id")?;
            let kind = obj.remove("kind").context("missing audit kind")?;
            obj.remove("scope");
            write!(
                out,
                "<article id='r{}'><h3>{}</h3><code>{}</code>",
                sha256_hex(id),
                escape(kind.as_str().context("invalid audit kind")?),
                escape(id)
            )?;
            display(&mut out, &row, &inventory.ids)?;
            if let Some(others) = inventory.cited_by.get(id) {
                write!(out, "<h4>Referenced by</h4><ul>")?;
                for other in others {
                    write!(
                        out,
                        "<li><a href='#r{}'>{}</a></li>",
                        sha256_hex(other),
                        escape(other)
                    )?;
                }
                write!(out, "</ul>")?;
            }
            write!(out, "</article>")?;
        }
        write!(out, "</section>")?;
    }
    write!(out, "</main></html>")?;
    out.flush()?;
    Ok(())
}
