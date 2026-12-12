//! Subconjunto de `xml.etree.ElementTree` para los `gamelist.xml`: lectura (sin
//! comentarios ni instrucciones, como el `TreeBuilder` por defecto), `indent` y
//! `tostring(..., encoding="utf-8", xml_declaration=True)` con el mismo formato.

use std::path::Path;

/// Tamaño máximo de un `gamelist.xml` que se lee (64 MiB).
pub const MAX_XML: u64 = 64 * 1024 * 1024;

/// Elemento con `text` y `tail`, como en ElementTree. Las etiquetas con espacio de
/// nombres se guardan como `{uri}nombre`.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Element {
    pub tag: String,
    pub attrib: Vec<(String, String)>,
    pub text: Option<String>,
    pub tail: Option<String>,
    pub children: Vec<Element>,
}

/// `ET.ParseError` (el texto procede del lector Rust, no de expat).
#[derive(Clone, Debug, PartialEq)]
pub struct ParseError(pub String);

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl Element {
    pub fn new(tag: &str) -> Self {
        Element {
            tag: tag.into(),
            ..Default::default()
        }
    }

    /// `findall(tag)`: hijos directos con esa etiqueta.
    pub fn findall<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.children.iter().filter(move |c| c.tag == tag)
    }

    pub fn find(&self, tag: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.tag == tag)
    }

    pub fn find_mut(&mut self, tag: &str) -> Option<&mut Element> {
        self.children.iter_mut().find(|c| c.tag == tag)
    }

    /// `findtext(tag)`: `None` sin hijo; cadena vacía si el hijo no tiene texto.
    pub fn findtext(&self, tag: &str) -> Option<&str> {
        self.find(tag).map(|c| c.text.as_deref().unwrap_or(""))
    }

    /// `ET.SubElement(self, tag)`
    pub fn sub_element(&mut self, tag: &str) -> &mut Element {
        self.children.push(Element::new(tag));
        self.children.last_mut().unwrap()
    }

    /// `self.remove(self.find(tag))` si existe.
    pub fn remove_first(&mut self, tag: &str) {
        if let Some(i) = self.children.iter().position(|c| c.tag == tag) {
            self.children.remove(i);
        }
    }

    fn iter<'a>(&'a self, out: &mut Vec<&'a Element>) {
        out.push(self);
        for c in &self.children {
            c.iter(out);
        }
    }
}

fn encoding_of(data: &[u8]) -> Option<String> {
    let head = data.strip_prefix(b"<?xml")?;
    let end = head.windows(2).position(|w| w == b"?>")?;
    let decl = std::str::from_utf8(&head[..end]).ok()?;
    let at = decl.find("encoding")?;
    let rest = decl[at + 8..].trim_start().strip_prefix('=')?.trim_start();
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let value = &rest[1..];
    Some(value[..value.find(quote)?].to_ascii_lowercase())
}

/// Texto del documento según su BOM o su declaración (UTF-8, UTF-16, Latin-1, ASCII).
fn decode(data: &[u8]) -> Result<String, ParseError> {
    let utf16 = |data: &[u8], le: bool| -> Result<String, ParseError> {
        let units: Vec<u16> = data
            .chunks(2)
            .map(|c| {
                let pair = [c[0], *c.get(1).unwrap_or(&0)];
                if le {
                    u16::from_le_bytes(pair)
                } else {
                    u16::from_be_bytes(pair)
                }
            })
            .collect();
        String::from_utf16(&units).map_err(|_| ParseError("not well-formed (invalid token)".into()))
    };
    if let Some(rest) = data.strip_prefix(b"\xef\xbb\xbf") {
        return std::str::from_utf8(rest)
            .map(str::to_owned)
            .map_err(|_| ParseError("not well-formed (invalid token)".into()));
    }
    if let Some(rest) = data.strip_prefix(b"\xff\xfe") {
        return utf16(rest, true);
    }
    if let Some(rest) = data.strip_prefix(b"\xfe\xff") {
        return utf16(rest, false);
    }
    match encoding_of(data).as_deref() {
        None | Some("utf-8" | "utf8") => std::str::from_utf8(data)
            .map(str::to_owned)
            .map_err(|_| ParseError("not well-formed (invalid token)".into())),
        Some("iso-8859-1" | "iso8859-1" | "latin-1" | "latin1" | "l1") => {
            Ok(data.iter().map(|&b| b as char).collect())
        }
        Some("us-ascii" | "ascii") if data.is_ascii() => {
            Ok(String::from_utf8(data.to_vec()).unwrap())
        }
        Some("us-ascii" | "ascii") => Err(ParseError("not well-formed (invalid token)".into())),
        Some(other) => Err(ParseError(format!("unknown encoding: {other}"))),
    }
}

fn qualified(namespace: Option<&str>, name: &str) -> String {
    match namespace {
        Some(ns) if !ns.is_empty() => format!("{{{ns}}}{name}"),
        _ => name.to_owned(),
    }
}

fn build(node: roxmltree::Node) -> Element {
    let mut element = Element {
        tag: qualified(node.tag_name().namespace(), node.tag_name().name()),
        attrib: node
            .attributes()
            .map(|a| (qualified(a.namespace(), a.name()), a.value().to_owned()))
            .collect(),
        ..Default::default()
    };
    // Los comentarios y las instrucciones no generan datos: el texto a su alrededor se une.
    let mut pending = String::new();
    let mut seen = false;
    for child in node.children() {
        if child.is_text() {
            pending.push_str(child.text().unwrap_or(""));
            seen = true;
        } else if child.is_element() {
            let text = seen.then(|| std::mem::take(&mut pending));
            match element.children.last_mut() {
                Some(last) => last.tail = text.filter(|t| !t.is_empty()),
                None => element.text = text.filter(|t| !t.is_empty()),
            }
            seen = false;
            element.children.push(build(child));
        }
    }
    let text = seen.then_some(pending).filter(|t| !t.is_empty());
    match element.children.last_mut() {
        Some(last) => last.tail = text,
        None => element.text = text,
    }
    element
}

/// `ET.fromstring(data)` / `ET.parse(archivo).getroot()`.
pub fn parse(data: &[u8]) -> Result<Element, ParseError> {
    let text = decode(data)?;
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let document = roxmltree::Document::parse_with_options(&text, options)
        .map_err(|e| ParseError(e.to_string()))?;
    Ok(build(document.root_element()))
}

/// Lee y analiza un archivo, con el límite de tamaño.
pub fn parse_file(path: &Path) -> Result<Element, String> {
    use std::io::Read;
    let mut data = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_XML + 1).read_to_end(&mut data))
        .map_err(|e| e.to_string())?;
    if data.len() as u64 > MAX_XML {
        return Err("El listado de juegos supera el tamaño máximo (64 MiB)".into());
    }
    parse(&data).map_err(|e| e.0)
}

const XML_WHITESPACE: &[char] = &[' ', '\t', '\n', '\r'];

fn blank(text: &Option<String>) -> bool {
    text.as_deref()
        .is_none_or(|t| t.trim_matches(XML_WHITESPACE).is_empty())
}

/// `ET.indent(tree)` con dos espacios.
pub fn indent(root: &mut Element) {
    fn children(elem: &mut Element, level: usize, indentations: &mut Vec<String>) {
        let child_level = level + 1;
        if indentations.len() <= child_level {
            let next = format!("{}  ", indentations[level]);
            indentations.push(next);
        }
        let child_indentation = indentations[child_level].clone();
        if blank(&elem.text) {
            elem.text = Some(child_indentation.clone());
        }
        for child in elem.children.iter_mut() {
            if !child.children.is_empty() {
                children(child, child_level, indentations);
            }
            if blank(&child.tail) {
                child.tail = Some(child_indentation.clone());
            }
        }
        let last = elem.children.last_mut().unwrap();
        if blank(&last.tail) {
            last.tail = Some(indentations[level].clone());
        }
    }
    if root.children.is_empty() {
        return;
    }
    let mut indentations = vec!["\n".to_string()];
    children(root, 0, &mut indentations);
}

fn escape_cdata(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn escape_attrib(text: &str) -> String {
    escape_cdata(text)
        .replace('"', "&quot;")
        .replace('\r', "&#13;")
        .replace('\n', "&#10;")
        .replace('\t', "&#09;")
}

const NAMESPACE_MAP: &[(&str, &str)] = &[
    ("http://www.w3.org/XML/1998/namespace", "xml"),
    ("http://www.w3.org/1999/xhtml", "html"),
    ("http://www.w3.org/1999/02/22-rdf-syntax-ns#", "rdf"),
    ("http://schemas.xmlsoap.org/wsdl/", "wsdl"),
    ("http://www.w3.org/2001/XMLSchema", "xs"),
    ("http://www.w3.org/2001/XMLSchema-instance", "xsi"),
    ("http://purl.org/dc/elements/1.1/", "dc"),
];

/// `_namespaces`: nombres cualificados y prefijos declarados (orden de aparición).
struct Names {
    qnames: Vec<(String, String)>,
    namespaces: Vec<(String, String)>,
}

impl Names {
    fn qname<'a>(&'a self, name: &'a str) -> &'a str {
        self.qnames
            .iter()
            .find(|(k, _)| k == name)
            .map_or(name, |(_, v)| v)
    }

    fn add(&mut self, name: &str) {
        if self.qnames.iter().any(|(k, _)| k == name) {
            return;
        }
        let value = match name.strip_prefix('{').and_then(|r| r.rsplit_once('}')) {
            Some((uri, local)) => {
                let prefix = match self.namespaces.iter().find(|(u, _)| u == uri) {
                    Some((_, p)) => p.clone(),
                    None => {
                        let prefix = NAMESPACE_MAP
                            .iter()
                            .find(|(u, _)| *u == uri)
                            .map(|(_, p)| p.to_string())
                            .unwrap_or_else(|| format!("ns{}", self.namespaces.len()));
                        if prefix != "xml" {
                            self.namespaces.push((uri.to_owned(), prefix.clone()));
                        }
                        prefix
                    }
                };
                if prefix.is_empty() {
                    local.to_owned()
                } else {
                    format!("{prefix}:{local}")
                }
            }
            None => name.to_owned(),
        };
        self.qnames.push((name.to_owned(), value));
    }
}

fn names(root: &Element) -> Names {
    let mut names = Names {
        qnames: Vec::new(),
        namespaces: Vec::new(),
    };
    let mut all = Vec::new();
    root.iter(&mut all);
    for e in all {
        names.add(&e.tag);
        for (k, _) in &e.attrib {
            names.add(k);
        }
    }
    names
}

fn serialize(out: &mut String, e: &Element, names: &Names, declare: bool) {
    let tag = names.qname(&e.tag);
    out.push('<');
    out.push_str(tag);
    if declare {
        let mut namespaces = names.namespaces.clone();
        namespaces.sort_by(|a, b| a.1.cmp(&b.1));
        for (uri, prefix) in namespaces {
            let k = if prefix.is_empty() {
                String::new()
            } else {
                format!(":{prefix}")
            };
            out.push_str(&format!(" xmlns{k}=\"{}\"", escape_attrib(&uri)));
        }
    }
    for (k, v) in &e.attrib {
        out.push_str(&format!(" {}=\"{}\"", names.qname(k), escape_attrib(v)));
    }
    let text = e.text.as_deref().filter(|t| !t.is_empty());
    if text.is_some() || !e.children.is_empty() {
        out.push('>');
        if let Some(t) = text {
            out.push_str(&escape_cdata(t));
        }
        for c in &e.children {
            serialize(out, c, names, false);
        }
        out.push_str("</");
        out.push_str(tag);
        out.push('>');
    } else {
        out.push_str(" />");
    }
    if let Some(tail) = e.tail.as_deref().filter(|t| !t.is_empty()) {
        out.push_str(&escape_cdata(tail));
    }
}

/// `ET.tostring(root, encoding="utf-8", xml_declaration=True)`
pub fn tostring(root: &Element) -> Vec<u8> {
    let names = names(root);
    let mut out = String::from("<?xml version='1.0' encoding='utf-8'?>\n");
    serialize(&mut out, root, &names, true);
    out.into_bytes()
}

/// `ET.fromstring(ET.tostring(e))`: copia sin `tail`. Como Base, falla si una
/// etiqueta o un atributo tienen caracteres no ASCII (`tostring` los escapa).
pub fn copy(e: &Element) -> Result<Element, ParseError> {
    fn local(name: &str) -> &str {
        name.rsplit_once('}').map_or(name, |(_, l)| l)
    }
    fn walk(e: &Element) -> Result<Element, ParseError> {
        if !local(&e.tag).is_ascii() || e.attrib.iter().any(|(k, _)| !local(k).is_ascii()) {
            return Err(ParseError("not well-formed (invalid token)".into()));
        }
        let lines = |t: &Option<String>| {
            t.as_ref()
                .map(|t| t.replace("\r\n", "\n").replace('\r', "\n"))
        };
        Ok(Element {
            tag: e.tag.clone(),
            attrib: e.attrib.clone(),
            text: lines(&e.text),
            tail: lines(&e.tail),
            children: e.children.iter().map(walk).collect::<Result<_, _>>()?,
        })
    }
    let mut copy = walk(e)?;
    copy.tail = None;
    Ok(copy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_matches_elementtree() {
        let root = parse(br#"<a x="1&#10;	" y="&lt;"><!--c-->t1<b/>mid<?p i?>z</a>"#).unwrap();
        assert_eq!(
            String::from_utf8(tostring(&root)).unwrap(),
            "<?xml version='1.0' encoding='utf-8'?>\n<a x=\"1&#10; \" y=\"&lt;\">t1<b />midz</a>"
        );
        let mut root = parse(b"<gameList><game><path>./a</path></game></gameList>").unwrap();
        indent(&mut root);
        assert_eq!(
            String::from_utf8(tostring(&root)).unwrap(),
            "<?xml version='1.0' encoding='utf-8'?>\n<gameList>\n  <game>\n    <path>./a</path>\n  </game>\n</gameList>"
        );
        let root =
            parse(br#"<r xmlns="urn:x" xmlns:h="http://www.w3.org/1999/xhtml"><h:p a="1"/></r>"#)
                .unwrap();
        assert_eq!(root.tag, "{urn:x}r");
        assert_eq!(
            String::from_utf8(tostring(&root)).unwrap(),
            "<?xml version='1.0' encoding='utf-8'?>\n<ns0:r xmlns:html=\"http://www.w3.org/1999/xhtml\" xmlns:ns0=\"urn:x\"><html:p a=\"1\" /></ns0:r>"
        );
        assert!(parse(b"<broken>").is_err());
    }
}
