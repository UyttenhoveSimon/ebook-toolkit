//! EPUB 3 writer for converted PDFs (port of `pdf/writer.py`).
use crate::constants::CTRL;
use crate::py::{escape, sub};

pub const CSS: &str = "body{margin:0 2%;font-family:serif;line-height:1.35}
p{margin:0;text-indent:1.2em;text-align:justify}
h1,h2,h3{text-align:left;page-break-after:avoid;margin:1.2em 0 .5em}
h1{font-size:1.5em}h2{font-size:1.25em}h3{font-size:1.05em}
h1+p,h2+p,h3+p,div.fig+p{text-indent:0}
p.cap{text-indent:0;text-align:center;font-size:.85em;margin:.2em 0 .8em}
p.note{text-indent:0;text-align:left;font-size:.8em;margin:.15em 0 .15em 1em}
p.toc{text-indent:0;text-align:left;margin:.1em 0}
p.li{text-indent:-1em;margin:.15em 0 .15em 1.4em;text-align:justify}
div.aside{margin:.8em 0;padding:.3em .6em;border:1px solid #999;font-size:.9em}
div.aside p{text-indent:0;margin:.2em 0}
pre.code{font-family:monospace;font-size:.8em;white-space:pre-wrap;text-align:left;margin:.6em 0;padding-left:.5em;border-left:2px solid #999}
div.fig{margin:.8em 0;text-align:center;page-break-inside:avoid}
div.fig img{max-width:100%;height:auto}
";

pub type Chapter = (Option<String>, Vec<String>);

pub fn write_epub(
    out: &str,
    title: &str,
    author: &str,
    lang: &str,
    chapters: &[Chapter],
    images: &[(String, Vec<u8>)],
    cover_png: &[u8],
) -> std::io::Result<()> {
    let clean = |x: &str| sub(&CTRL, "", x);
    let (title, author) = (clean(title), clean(author));
    let uid = uuid::Uuid::new_v4();
    let mut files: Vec<(String, Vec<u8>)> = vec![];
    let mut put = |n: &str, b: Vec<u8>| files.push((n.to_string(), b));
    put(
        "META-INF/container.xml",
        br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#.to_vec(),
    );
    put("OEBPS/style.css", CSS.as_bytes().to_vec());
    put("OEBPS/images/cover.png", cover_png.to_vec());
    for (name, data) in images {
        put(&format!("OEBPS/images/{name}"), data.clone());
    }
    let (mut manifest, mut spine, mut nav) = (String::new(), String::new(), String::new());
    put(
        "OEBPS/cover.xhtml",
        format!(
            r#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>{}</title><style>body{{margin:0;text-align:center}}img{{max-width:100%;max-height:100%}}</style></head><body epub:type="cover"><img src="images/cover.png" alt="cover"/></body></html>"#,
            escape(&title)
        )
        .into_bytes(),
    );
    for (i, (ct, body)) in chapters.iter().enumerate() {
        let fname = format!("ch{i:03}.xhtml");
        let ct = ct.as_deref().map(clean).unwrap_or_default();
        let label = if !ct.is_empty() {
            ct
        } else if lang == "fr" {
            format!("Partie {}", i + 1)
        } else {
            format!("Part {}", i + 1)
        };
        let body: Vec<String> = body.iter().map(|b| clean(b)).collect();
        let doc = format!(
            r#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml" xml:lang="{lang}"><head><title>{}</title><link rel="stylesheet" href="style.css"/></head><body>{}</body></html>"#,
            escape(&label),
            body.join("\n")
        );
        put(&format!("OEBPS/{fname}"), doc.into_bytes());
        manifest.push_str(&format!(
            r#"<item id="c{i}" href="{fname}" media-type="application/xhtml+xml"/>"#
        ));
        spine.push_str(&format!(r#"<itemref idref="c{i}"/>"#));
        nav.push_str(&format!(
            r#"<li><a href="{fname}">{}</a></li>"#,
            escape(&label)
        ));
    }
    put(
        "OEBPS/nav.xhtml",
        format!(r#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>TOC</title></head><body><nav epub:type="toc"><ol>{nav}</ol></nav></body></html>"#).into_bytes(),
    );
    let imgs: String = images
        .iter()
        .enumerate()
        .map(|(k, (n, _))| format!(r#"<item id="i{k}" href="images/{n}" media-type="image/png"/>"#))
        .collect();
    let opf = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:identifier id="uid">urn:uuid:{uid}</dc:identifier><dc:title>{}</dc:title>
<dc:creator>{}</dc:creator><dc:language>{lang}</dc:language>
<meta property="dcterms:modified">2026-12-12T00:00:00Z</meta><meta name="cover" content="cover-img"/></metadata>
<manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
<item id="css" href="style.css" media-type="text/css"/>
<item id="cover-img" href="images/cover.png" media-type="image/png" properties="cover-image"/>
<item id="cover" href="cover.xhtml" media-type="application/xhtml+xml"/>
{manifest}{imgs}</manifest>
<spine><itemref idref="cover"/>{spine}</spine></package>"#,
        escape(&title),
        escape(&author)
    );
    put("OEBPS/content.opf", opf.into_bytes());
    etk_epub::zipfile::write_epub(out, &files).map_err(std::io::Error::other)
}
