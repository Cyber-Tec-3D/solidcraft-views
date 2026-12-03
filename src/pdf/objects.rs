//! The objects of a PDF file: the syntax (numbers, strings, names, arrays, dictionaries,
//! references, streams), finding every object in the file, and decoding streams.
//!
//! Objects are found by scanning the file for "N G obj", not through its cross-reference table,
//! which copes with damaged files and with incremental updates (a later object of the same
//! number wins). Objects packed into object streams (PDF 1.5 on) are read from those.

use crate::map::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub enum Obj {
    Null,
    Bool(bool),
    Num(f64),
    Str(Vec<u8>),
    Name(String),
    Array(Vec<Obj>),
    Dict(Dict),
    Ref(u32),
    /// A stream's dictionary and its data, still encoded.
    Stream(Dict, Vec<u8>),
}

pub type Dict = HashMap<String, Obj>;

impl Obj {
    pub fn num(&self) -> Option<f64> {
        match self {
            Obj::Num(n) => Some(*n),
            _ => None,
        }
    }

    pub fn name(&self) -> Option<&str> {
        match self {
            Obj::Name(n) => Some(n),
            _ => None,
        }
    }

    pub fn array(&self) -> Option<&[Obj]> {
        match self {
            Obj::Array(a) => Some(a),
            _ => None,
        }
    }

    pub fn dict(&self) -> Option<&Dict> {
        match self {
            Obj::Dict(d) | Obj::Stream(d, _) => Some(d),
            _ => None,
        }
    }
}

/// Reads PDF syntax from bytes.
pub struct Lexer<'a> {
    pub data: &'a [u8],
    pub pos: usize,
}

pub fn is_white(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | b'\n' | b'\x0c' | b'\0')
}

pub fn is_delim(c: u8) -> bool {
    matches!(c, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

impl<'a> Lexer<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Lexer { data, pos: 0 }
    }

    pub fn skip_white(&mut self) {
        while self.pos < self.data.len() {
            let c = self.data[self.pos];
            if is_white(c) {
                self.pos += 1;
            } else if c == b'%' {
                while self.pos < self.data.len() && !matches!(self.data[self.pos], b'\r' | b'\n') {
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    /// A run of regular characters: a keyword or a number.
    pub fn word(&mut self) -> &'a [u8] {
        let start = self.pos;
        while self.pos < self.data.len() && !is_white(self.data[self.pos]) && !is_delim(self.data[self.pos]) {
            self.pos += 1;
        }
        &self.data[start..self.pos]
    }

    /// The next object, or `None` at the end or at something that is not an object (a keyword
    /// such as "endobj", or an operator in a content stream, which `keyword` returns).
    pub fn object(&mut self) -> Option<Obj> {
        self.skip_white();
        let c = self.peek()?;
        match c {
            b'/' => {
                self.pos += 1;
                let raw = self.word();
                Some(Obj::Name(name(raw)))
            }
            b'(' => Some(Obj::Str(self.literal())),
            b'<' if self.data.get(self.pos + 1) == Some(&b'<') => {
                self.pos += 2;
                let mut dict = Dict::default();
                loop {
                    self.skip_white();
                    match self.peek() {
                        Some(b'>') => {
                            self.pos += 2;
                            break;
                        }
                        Some(b'/') => {
                            self.pos += 1;
                            let key = name(self.word());
                            let value = self.object().unwrap_or(Obj::Null);
                            dict.insert(key, value);
                        }
                        None => break,
                        // Something unexpected: skip it rather than loop.
                        Some(_) => {
                            if self.object().is_none() {
                                self.pos += 1;
                            }
                        }
                    }
                }
                Some(Obj::Dict(dict))
            }
            b'<' => Some(Obj::Str(self.hex())),
            b'[' => {
                self.pos += 1;
                let mut items = Vec::new();
                loop {
                    self.skip_white();
                    match self.peek() {
                        Some(b']') => {
                            self.pos += 1;
                            break;
                        }
                        None => break,
                        _ => match self.object() {
                            Some(o) => items.push(o),
                            None => {
                                // A keyword inside an array: skip it.
                                let w = self.word();
                                if w.is_empty() {
                                    self.pos += 1;
                                }
                            }
                        },
                    }
                }
                Some(Obj::Array(items))
            }
            b'+' | b'-' | b'.' | b'0'..=b'9' => {
                let save = self.pos;
                let first = self.word();
                let Some(n) = number(first) else {
                    self.pos = save;
                    return None;
                };
                // "N G R" is a reference.
                if n >= 0.0 && n.fract() == 0.0 && !first.contains(&b'.') {
                    let after = self.pos;
                    self.skip_white();
                    let g = self.word();
                    if !g.is_empty() && g.iter().all(u8::is_ascii_digit) {
                        self.skip_white();
                        if self.peek() == Some(b'R') && self.data.get(self.pos + 1).is_none_or(|c| is_white(*c) || is_delim(*c)) {
                            self.pos += 1;
                            return Some(Obj::Ref(n as u32));
                        }
                    }
                    self.pos = after;
                }
                Some(Obj::Num(n))
            }
            _ => {
                let save = self.pos;
                match self.word() {
                    b"true" => Some(Obj::Bool(true)),
                    b"false" => Some(Obj::Bool(false)),
                    b"null" => Some(Obj::Null),
                    _ => {
                        self.pos = save;
                        None
                    }
                }
            }
        }
    }

    fn literal(&mut self) -> Vec<u8> {
        self.pos += 1;
        let mut out = Vec::new();
        let mut depth = 1;
        while self.pos < self.data.len() {
            let c = self.data[self.pos];
            self.pos += 1;
            match c {
                b'\\' => {
                    let Some(&e) = self.data.get(self.pos) else { break };
                    self.pos += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'\r' => {
                            if self.data.get(self.pos) == Some(&b'\n') {
                                self.pos += 1;
                            }
                        }
                        b'\n' => {}
                        b'0'..=b'7' => {
                            let mut v = (e - b'0') as u32;
                            for _ in 0..2 {
                                match self.data.get(self.pos) {
                                    Some(&d @ b'0'..=b'7') => {
                                        v = v * 8 + (d - b'0') as u32;
                                        self.pos += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push(v as u8);
                        }
                        other => out.push(other),
                    }
                }
                b'(' => {
                    depth += 1;
                    out.push(c);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    out.push(c);
                }
                _ => out.push(c),
            }
        }
        out
    }

    fn hex(&mut self) -> Vec<u8> {
        self.pos += 1;
        let mut digits = Vec::new();
        while self.pos < self.data.len() && self.data[self.pos] != b'>' {
            let c = self.data[self.pos];
            if c.is_ascii_hexdigit() {
                digits.push(c);
            }
            self.pos += 1;
        }
        self.pos += 1;
        if digits.len() % 2 == 1 {
            digits.push(b'0');
        }
        digits.chunks(2).map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap_or(0)).collect()
    }
}

/// A name's text, with #xx escapes decoded.
fn name(raw: &[u8]) -> String {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'#' && i + 2 < raw.len() {
            if let Some(v) = raw.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(raw[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn number(raw: &[u8]) -> Option<f64> {
    let s = std::str::from_utf8(raw).ok()?;
    if s.is_empty() {
        return None;
    }
    // Some writers emit "--5" or "5-"; take what reads.
    s.parse::<f64>().ok().or_else(|| s.trim_start_matches('-').parse::<f64>().ok().map(|v| -v)).filter(|v| v.is_finite())
}

/// Every object in the file, by number.
pub struct File {
    pub objects: HashMap<u32, Obj>,
    /// The trailer's (or cross-reference stream's) /Root, when one was found.
    pub root: Option<u32>,
}

impl File {
    pub fn read(data: &[u8]) -> File {
        let mut objects: HashMap<u32, Obj> = HashMap::default();
        let mut root = None;
        let mut i = 0;
        while let Some(at) = find(data, b"obj", i) {
            i = at + 3;
            // "obj" must be a keyword after "N G".
            if data.get(at + 3).is_some_and(|c| !is_white(*c) && !is_delim(*c)) {
                continue;
            }
            let Some((num, start)) = header_before(data, at) else { continue };
            let _ = start;
            let mut lx = Lexer::new(data);
            lx.pos = at + 3;
            let Some(obj) = lx.object() else { continue };
            let obj = match obj {
                Obj::Dict(d) => {
                    lx.skip_white();
                    if data[lx.pos..].starts_with(b"stream") {
                        let mut p = lx.pos + 6;
                        if data.get(p) == Some(&b'\r') {
                            p += 1;
                        }
                        if data.get(p) == Some(&b'\n') {
                            p += 1;
                        }
                        let declared = match d.get("Length") {
                            Some(Obj::Num(n)) if *n >= 0.0 => Some(*n as usize),
                            _ => None,
                        };
                        // Trust /Length when "endstream" follows it; else search for it.
                        let end = declared
                            .filter(|&n| p + n <= data.len() && {
                                let mut q = p + n;
                                while q < data.len() && is_white(data[q]) {
                                    q += 1;
                                }
                                data[q..].starts_with(b"endstream")
                            })
                            .map(|n| p + n)
                            .or_else(|| find(data, b"endstream", p).map(|e| {
                                let mut e = e;
                                while e > p && matches!(data[e - 1], b'\r' | b'\n') {
                                    e -= 1;
                                }
                                e
                            }))
                            .unwrap_or(data.len());
                        i = end;
                        Obj::Stream(d, data[p..end].to_vec())
                    } else {
                        i = lx.pos;
                        Obj::Dict(d)
                    }
                }
                other => {
                    i = lx.pos;
                    other
                }
            };
            if let Obj::Stream(d, _) = &obj {
                if d.get("Type").and_then(Obj::name) == Some("XRef") {
                    if let Some(Obj::Ref(r)) = d.get("Root") {
                        root = Some(*r);
                    }
                }
            }
            objects.insert(num, obj);
        }
        // Trailers name the catalog; the last one wins, as updates come after.
        let mut t = 0;
        while let Some(at) = find(data, b"trailer", t) {
            t = at + 7;
            let mut lx = Lexer::new(data);
            lx.pos = t;
            if let Some(Obj::Dict(d)) = lx.object() {
                if let Some(Obj::Ref(r)) = d.get("Root") {
                    root = Some(*r);
                }
            }
        }
        let mut file = File { objects, root };
        file.unpack_object_streams();
        file
    }

    /// Objects packed in object streams join the rest, unless an object of that number was
    /// written plainly (an update made after the stream).
    fn unpack_object_streams(&mut self) {
        let streams: Vec<(Dict, Vec<u8>)> = self
            .objects
            .values()
            .filter_map(|o| match o {
                Obj::Stream(d, data) if d.get("Type").and_then(Obj::name) == Some("ObjStm") => Some((d.clone(), data.clone())),
                _ => None,
            })
            .collect();
        for (d, raw) in streams {
            let Some(data) = decode(&d, &raw, self) else { continue };
            let n = d.get("N").and_then(Obj::num).unwrap_or(0.0) as usize;
            let first = d.get("First").and_then(Obj::num).unwrap_or(0.0) as usize;
            let mut lx = Lexer::new(&data);
            let mut entries = Vec::new();
            for _ in 0..n {
                let (Some(Obj::Num(num)), Some(Obj::Num(off))) = (lx.object(), lx.object()) else { break };
                entries.push((num as u32, off as usize));
            }
            for (num, off) in entries {
                if self.objects.contains_key(&num) || first + off >= data.len() {
                    continue;
                }
                let mut lx = Lexer::new(&data);
                lx.pos = first + off;
                if let Some(obj) = lx.object() {
                    self.objects.insert(num, obj);
                }
            }
        }
    }

    /// An object, following references.
    pub fn get<'a>(&'a self, obj: &'a Obj) -> &'a Obj {
        let mut o = obj;
        for _ in 0..16 {
            match o {
                Obj::Ref(r) => match self.objects.get(r) {
                    Some(next) => o = next,
                    None => return &Obj::Null,
                },
                _ => return o,
            }
        }
        &Obj::Null
    }

    /// A dictionary's entry, references followed.
    pub fn key<'a>(&'a self, dict: &'a Dict, key: &str) -> Option<&'a Obj> {
        dict.get(key).map(|o| self.get(o)).filter(|o| !matches!(o, Obj::Null))
    }

    /// The catalog: the trailer's /Root, or else the object that says it is one.
    pub fn catalog(&self) -> Option<&Dict> {
        if let Some(d) = self.root.and_then(|r| self.objects.get(&r)).and_then(Obj::dict) {
            return Some(d);
        }
        let mut found: Vec<(&u32, &Obj)> = self.objects.iter().filter(|(_, o)| o.dict().and_then(|d| d.get("Type")).and_then(Obj::name) == Some("Catalog")).collect();
        found.sort_by_key(|(n, _)| **n);
        found.last().and_then(|(_, o)| o.dict())
    }

    /// The pages in order, each with the resources and boxes it inherits.
    pub fn pages(&self) -> Vec<Dict> {
        let mut out = Vec::new();
        if let Some(root) = self.catalog().and_then(|c| self.key(c, "Pages")).and_then(Obj::dict) {
            self.walk(root, &Dict::default(), &mut out, 0);
        }
        out
    }

    fn walk(&self, node: &Dict, inherited: &Dict, out: &mut Vec<Dict>, depth: usize) {
        if depth > 32 {
            return;
        }
        let mut here = inherited.clone();
        for key in ["Resources", "MediaBox", "CropBox", "Rotate"] {
            if let Some(v) = node.get(key) {
                here.insert(key.to_string(), v.clone());
            }
        }
        match self.key(node, "Kids").and_then(Obj::array) {
            Some(kids) => {
                for kid in kids {
                    if let Some(d) = self.get(kid).dict() {
                        self.walk(d, &here, out, depth + 1);
                    }
                }
            }
            None => {
                let mut page = node.clone();
                for (k, v) in here {
                    page.entry(k).or_insert(v);
                }
                out.push(page);
            }
        }
    }
}

/// The first place `needle` occurs in `data` at or after `from`.
pub fn find(data: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from >= data.len() || needle.is_empty() {
        return None;
    }
    data[from..].windows(needle.len()).position(|w| w == needle).map(|p| p + from)
}

/// For "obj" at `at`, the object number of "N G obj" before it.
fn header_before(data: &[u8], at: usize) -> Option<(u32, usize)> {
    let mut p = at;
    let skip_back_white = |p: &mut usize| {
        while *p > 0 && is_white(data[*p - 1]) {
            *p -= 1;
        }
    };
    let digits_back = |p: &mut usize| -> Option<usize> {
        let end = *p;
        while *p > 0 && data[*p - 1].is_ascii_digit() {
            *p -= 1;
        }
        (end > *p).then_some(*p)
    };
    skip_back_white(&mut p);
    let g_end = p;
    digits_back(&mut p)?;
    let _gen = &data[p..g_end];
    if p == 0 || !is_white(data[p - 1]) {
        return None;
    }
    skip_back_white(&mut p);
    let n_end = p;
    let start = digits_back(&mut p)?;
    if p > 0 && !(is_white(data[p - 1]) || is_delim(data[p - 1]) || data[p - 1] == b'>') {
        return None;
    }
    let num: u32 = std::str::from_utf8(&data[start..n_end]).ok()?.parse().ok()?;
    Some((num, start))
}

/// A stream's data, its filters undone. `None` for a filter not handled (images' DCT, JBIG2 and
/// the like, which drawings' content does not use).
pub fn decode(dict: &Dict, raw: &[u8], file: &File) -> Option<Vec<u8>> {
    let filters: Vec<String> = match dict.get("Filter").map(|f| file.get(f)) {
        Some(Obj::Name(n)) => vec![n.clone()],
        Some(Obj::Array(a)) => a.iter().filter_map(|f| file.get(f).name().map(str::to_string)).collect(),
        _ => Vec::new(),
    };
    let params: Vec<Option<&Dict>> = match dict.get("DecodeParms").map(|p| file.get(p)) {
        Some(Obj::Dict(d)) => vec![Some(d)],
        Some(Obj::Array(a)) => a.iter().map(|p| file.get(p).dict()).collect(),
        _ => Vec::new(),
    };
    let mut data = raw.to_vec();
    for (k, f) in filters.iter().enumerate() {
        data = match f.as_str() {
            "FlateDecode" | "Fl" => {
                let out = miniz_oxide::inflate::decompress_to_vec_zlib(&data)
                    .or_else(|_| miniz_oxide::inflate::decompress_to_vec(&data))
                    .ok()?;
                match params.get(k).copied().flatten() {
                    Some(p) => unpredict(out, p, file)?,
                    None => out,
                }
            }
            "ASCIIHexDecode" | "AHx" => {
                let mut lx = Lexer::new(b"");
                let mut wrapped = vec![b'<'];
                wrapped.extend_from_slice(&data);
                if !data.contains(&b'>') {
                    wrapped.push(b'>');
                }
                lx.data = &wrapped;
                lx.hex()
            }
            "ASCII85Decode" | "A85" => ascii85(&data)?,
            _ => return None,
        };
    }
    Some(data)
}

/// Undoes a PNG predictor (/Predictor 10 to 15), as cross-reference and object streams use.
fn unpredict(data: Vec<u8>, params: &Dict, file: &File) -> Option<Vec<u8>> {
    let predictor = params.get("Predictor").map(|p| file.get(p)).and_then(Obj::num).unwrap_or(1.0) as u32;
    if predictor < 10 {
        return Some(data);
    }
    let colors = params.get("Colors").map(|p| file.get(p)).and_then(Obj::num).unwrap_or(1.0) as usize;
    let bits = params.get("BitsPerComponent").map(|p| file.get(p)).and_then(Obj::num).unwrap_or(8.0) as usize;
    let columns = params.get("Columns").map(|p| file.get(p)).and_then(Obj::num).unwrap_or(1.0) as usize;
    let bpp = (colors * bits).div_ceil(8).max(1);
    let row = (colors * bits * columns).div_ceil(8);
    let mut out = Vec::with_capacity(data.len());
    let mut prev = vec![0u8; row];
    for chunk in data.chunks(row + 1) {
        if chunk.len() < row + 1 {
            break;
        }
        let kind = chunk[0];
        let mut cur = chunk[1..].to_vec();
        for i in 0..row {
            let left = if i >= bpp { cur[i - bpp] } else { 0 };
            let up = prev[i];
            let upleft = if i >= bpp { prev[i - bpp] } else { 0 };
            cur[i] = match kind {
                1 => cur[i].wrapping_add(left),
                2 => cur[i].wrapping_add(up),
                3 => cur[i].wrapping_add(((left as u16 + up as u16) / 2) as u8),
                4 => {
                    let p = left as i16 + up as i16 - upleft as i16;
                    let (pa, pb, pc) = ((p - left as i16).abs(), (p - up as i16).abs(), (p - upleft as i16).abs());
                    let pred = if pa <= pb && pa <= pc { left } else if pb <= pc { up } else { upleft };
                    cur[i].wrapping_add(pred)
                }
                _ => cur[i],
            };
        }
        out.extend_from_slice(&cur);
        prev = cur;
    }
    Some(out)
}

fn ascii85(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut group = Vec::with_capacity(5);
    let mut chars = data.iter().copied().filter(|c| !is_white(*c)).peekable();
    if data.starts_with(b"<~") {
        chars.next();
        chars.next();
    }
    while let Some(c) = chars.next() {
        match c {
            b'~' => break,
            b'z' if group.is_empty() => out.extend_from_slice(&[0, 0, 0, 0]),
            b'!'..=b'u' => {
                group.push(c - b'!');
                if group.len() == 5 {
                    let v = group.iter().fold(0u64, |a, &d| a * 85 + d as u64);
                    out.extend_from_slice(&(v as u32).to_be_bytes());
                    group.clear();
                }
            }
            _ => return None,
        }
    }
    if !group.is_empty() {
        let n = group.len();
        while group.len() < 5 {
            group.push(84);
        }
        let v = group.iter().fold(0u64, |a, &d| a * 85 + d as u64);
        out.extend_from_slice(&(v as u32).to_be_bytes()[..n - 1]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Obj {
        Lexer::new(s.as_bytes()).object().unwrap()
    }

    #[test]
    fn the_syntax() {
        assert_eq!(parse("  42 "), Obj::Num(42.0));
        assert_eq!(parse("-.5"), Obj::Num(-0.5));
        assert_eq!(parse("/Na#20me"), Obj::Name("Na me".into()));
        assert_eq!(parse("(a\\(b\\)c\\101(d))"), Obj::Str(b"a(b)cA(d)".to_vec()));
        assert_eq!(parse("<48 49 7>"), Obj::Str(b"HIp".to_vec()));
        assert_eq!(parse("[1 2 0 R /x]"), Obj::Array(vec![Obj::Num(1.0), Obj::Ref(2), Obj::Name("x".into())]));
        let Obj::Dict(d) = parse("<< /A 1 /B << /C [true null] >> /D 7 0 R >>") else { panic!() };
        assert_eq!(d["A"], Obj::Num(1.0));
        assert_eq!(d["D"], Obj::Ref(7));
        assert_eq!(d["B"].dict().unwrap()["C"], Obj::Array(vec![Obj::Bool(true), Obj::Null]));
    }

    #[test]
    fn objects_streams_and_a_later_update_winning() {
        let pdf = b"%PDF-1.4\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
                    3 0 obj << /Length 5 >> stream\nhello\nendstream endobj\n\
                    3 0 obj << /Length 3 >> stream\nbye\nendstream endobj\n\
                    trailer << /Root 1 0 R >>\n%%EOF";
        let f = File::read(pdf);
        assert_eq!(f.root, Some(1));
        assert_eq!(f.objects[&3], Obj::Stream([("Length".to_string(), Obj::Num(3.0))].into_iter().collect(), b"bye".to_vec()));
    }

    #[test]
    fn ascii85_and_hex() {
        assert_eq!(ascii85(b"<~87cURD]i,\"Ebo80~>").unwrap(), b"Hello World!".to_vec());
        assert_eq!(ascii85(b"87cURD]i,\"Ebo7~>").unwrap(), b"Hello World".to_vec());
    }
}
