//! `cf-lexer.c` : découpage en jetons façon C (commentaires remplacés par
//! un espace, lignes coupées par `\` recollées, chaînes) puis
//! préprocesseur (`#include "…"`, `#define` avec ou sans paramètres,
//! `#undef`, `#ifdef`, `#ifndef`, `#if`, `#elif`, `#else`, `#endif`), avec
//! les mêmes particularités que libobs.

use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    None,
    Name,
    Num,
    SpaceTab,
    Newline,
    Str,
    Other,
}

/// `struct cf_token` : texte recollé, fichier et position (ligne,
/// colonne) de son début dans le texte d'origine.
#[derive(Clone, Debug)]
pub struct Token {
    pub kind: Kind,
    pub text: Rc<str>,
    pub file: Rc<str>,
    pub row: u32,
    pub col: u32,
}

impl Token {
    pub fn is(&self, s: &str) -> bool {
        &*self.text == s
    }
    pub fn first(&self) -> u8 {
        self.text.as_bytes().first().copied().unwrap_or(0)
    }
    fn none(file: &Rc<str>, row: u32, col: u32) -> Self {
        Token { kind: Kind::None, text: Rc::from(""), file: file.clone(), row, col }
    }
}

/// `LEX_ERROR` / `LEX_WARNING`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
}

#[derive(Clone, Debug)]
pub struct Message {
    pub file: Rc<str>,
    pub row: u32,
    pub col: u32,
    pub text: String,
    pub level: Level,
}

/// `error_data_buildstring`
pub fn build_string(list: &[Message]) -> String {
    list.iter().map(|m| format!("{} ({}, {}): {}\n", m.file, m.row, m.col, m.text)).collect()
}

/// `dstr_safe_printf` : `$1`, `$2`, `$3` remplacés.
pub fn fmt(msg: &str, v1: &str) -> String {
    msg.replace("$1", v1)
}

fn is_newline(c: u8) -> bool {
    c == b'\r' || c == b'\n'
}
fn is_space_or_tab(c: u8) -> bool {
    c == b' ' || c == b'\t'
}
fn is_whitespace(c: u8) -> bool {
    c == b' ' || c == b'\r' || c == b'\t' || c == b'\n'
}
fn newline_size(s: &[u8], i: usize) -> usize {
    let a = s.get(i).copied().unwrap_or(0);
    let b = s.get(i + 1).copied().unwrap_or(0);
    if (a == b'\r' && b == b'\n') || (a == b'\n' && b == b'\r') {
        2
    } else if is_newline(a) {
        1
    } else {
        0
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Base {
    None,
    Alpha,
    Digit,
    White,
    Other,
}

fn char_type(c: u8) -> Base {
    if is_whitespace(c) {
        Base::White
    } else if c.is_ascii_digit() {
        Base::Digit
    } else if c.is_ascii_alphabetic() {
        Base::Alpha
    } else {
        Base::Other
    }
}

/// `lexer_getbasetoken` (espaces gardés) : `(début, fin, type)`.
fn base_token(s: &[u8], offset: &mut usize) -> Option<(usize, usize, Base)> {
    let mut off = *offset;
    let mut start = None;
    let mut ty = Base::None;
    while off < s.len() && s[off] != 0 {
        let ch = s[off];
        off += 1;
        let nt = char_type(ch);
        if ty == Base::None {
            start = Some(off - 1);
            ty = nt;
            if ty != Base::Digit && ty != Base::Alpha {
                let next = s.get(off).copied().unwrap_or(0);
                if is_newline(ch) && ((ch == b'\r' && next == b'\n') || (ch == b'\n' && next == b'\r')) {
                    off += 1;
                }
                break;
            }
        } else if ty != nt {
            off -= 1;
            break;
        }
    }
    *offset = off;
    let st = start?;
    (off > st).then_some((st, off, ty))
}

fn is_splice(s: &[u8], i: usize) -> bool {
    s.get(i) == Some(&b'\\') && s.get(i + 1).is_some_and(|c| is_newline(*c))
}

fn pass_splices(s: &[u8], i: &mut usize) {
    while is_splice(s, *i) {
        *i += 1 + newline_size(s, *i + 1);
    }
}

fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

/// `lexer_getstroffset`
fn row_col(s: &[u8], upto: usize) -> (u32, u32) {
    let (mut row, mut col) = (1u32, 1u32);
    let mut i = 0;
    while i < upto.min(s.len()) {
        if is_newline(s[i]) {
            i += newline_size(s, i) - 1;
            col = 1;
            row += 1;
        } else {
            col += 1;
        }
        i += 1;
    }
    (row, col)
}

/// `cf_lexer_lex` : jetons et `false` pour un commentaire `/*` non fermé.
pub fn lex(text: &str, file: &str) -> (Vec<Token>, bool) {
    let s = text.as_bytes();
    let file: Rc<str> = Rc::from(file);
    let mut toks: Vec<Token> = Vec::new();
    let mut offset = 0usize;
    let mut unexpected_eof = false;
    // Lignes calculées une seule fois par jeton, au fil de l'eau.
    let mut pos_cache = (0usize, 1u32, 1u32);
    let mut pos = |upto: usize| -> (u32, u32) {
        let (from, r, c) = pos_cache;
        let (row, col) = if upto >= from {
            let (dr, dc) = row_col(&s[from..], upto - from);
            if dr > 1 { (r + dr - 1, dc) } else { (r, c + dc - 1) }
        } else {
            row_col(s, upto)
        };
        pos_cache = (upto, row, col);
        (row, col)
    };
    loop {
        // `cf_lexer_nexttoken`
        let mut out = String::new();
        let mut start_ty = Base::None;
        let mut start_first = 0u8;
        let mut wrote = false;
        let mut unmerged = 0usize;
        let mut kind = None;
        while let Some((b0, b1, mut ty)) = base_token(s, &mut offset) {
            let first = s[b0];
            if first == b'_' {
                ty = Base::Alpha;
            }
            if is_splice(s, b0) {
                offset += newline_size(s, b0 + 1);
                continue;
            }
            if !wrote {
                unmerged = b0;
                // Commentaire : un espace.
                let mut o = b0 + 1;
                if first == b'/' {
                    pass_splices(s, &mut o);
                    let c = at(s, o);
                    if c == b'*' || c == b'/' {
                        out.push(' ');
                        if c == b'/' {
                            loop {
                                o += 1;
                                if at(s, o) == 0 || is_newline(at(s, o)) {
                                    break;
                                }
                                pass_splices(s, &mut o);
                            }
                        } else {
                            let mut was_star = false;
                            unexpected_eof = true;
                            loop {
                                o += 1;
                                if at(s, o) == 0 {
                                    break;
                                }
                                pass_splices(s, &mut o);
                                if was_star && at(s, o) == b'/' {
                                    o += 1;
                                    unexpected_eof = false;
                                    break;
                                }
                                was_star = at(s, o) == b'*';
                            }
                        }
                        offset = o.min(s.len());
                        kind = Some(Kind::SpaceTab);
                        break;
                    }
                }
                // Chaînes.
                let include = is_include(&toks);
                let delim = if first == b'<' && include {
                    Some((b'>', false))
                } else if first == b'"' || first == b'\'' {
                    Some((first, !include))
                } else {
                    None
                };
                if let Some((d, esc_ok)) = delim {
                    out.push(first as char);
                    let mut o = b1;
                    let mut escaped = false;
                    let mut bytes = vec![first];
                    while at(s, o) != 0 {
                        pass_splices(s, &mut o);
                        let c = at(s, o);
                        if c == d {
                            if !escaped {
                                bytes.push(c);
                                o += 1;
                                break;
                            }
                        } else if is_newline(c) || c == 0 {
                            break;
                        }
                        bytes.push(c);
                        escaped = esc_ok && c == b'\\';
                        o += 1;
                    }
                    offset = o;
                    out = String::from_utf8_lossy(&bytes).into_owned();
                    kind = Some(Kind::Str);
                    break;
                }
                start_ty = ty;
                start_first = first;
                wrote = true;
            } else if token_break(&mut start_ty, start_first, ty, first) {
                offset = b0;
                break;
            }
            out.push_str(&String::from_utf8_lossy(&s[b0..b1]));
        }
        let kind = match kind {
            Some(k) => k,
            None if wrote => match start_ty {
                Base::Alpha => Kind::Name,
                Base::Digit => Kind::Num,
                Base::White if is_newline(out.as_bytes()[0]) => Kind::Newline,
                Base::White => Kind::SpaceTab,
                _ => Kind::Other,
            },
            None => break,
        };
        let (row, col) = pos(unmerged);
        // Espaces consécutifs fusionnés.
        if let Some(last) = toks.last_mut()
            && is_space_or_tab(last.first())
            && is_space_or_tab(out.as_bytes().first().copied().unwrap_or(0))
        {
            let mut t = last.text.to_string();
            t.push_str(&out);
            last.text = Rc::from(t);
            continue;
        }
        toks.push(Token { kind, text: Rc::from(out), file: file.clone(), row, col });
    }
    let (row, col) = pos(s.len());
    toks.push(Token::none(&file, row, col));
    (toks, !unexpected_eof)
}

/// `cf_is_token_break`
fn token_break(start: &mut Base, start_first: u8, ty: Base, first: u8) -> bool {
    match *start {
        Base::Alpha => ty == Base::Other || ty == Base::White,
        Base::Digit => ty == Base::White || (ty == Base::Other && first != b'.'),
        Base::White => !(is_space_or_tab(start_first) && is_space_or_tab(first)),
        Base::Other => {
            if start_first == b'.' && ty == Base::Digit {
                *start = Base::Digit;
                false
            } else {
                true
            }
        }
        Base::None => true,
    }
}

/// `cf_lexer_is_include`
fn is_include(toks: &[Token]) -> bool {
    let mut inc = false;
    let mut pp = false;
    for t in toks.iter().rev() {
        if is_space_or_tab(t.first()) {
            continue;
        }
        if !inc {
            if !t.is("include") && !t.is("import") {
                break;
            }
            inc = true;
        } else if !pp {
            if t.first() != b'#' {
                break;
            }
            pp = true;
        } else {
            return is_newline(t.first());
        }
    }
    pp && inc
}

/// `cf_literal_to_str` : chaîne sans guillemets, échappements traduits.
pub fn literal_to_str(lit: &str) -> Option<String> {
    let b = lit.as_bytes();
    if b.len() < 2 || b[0] != b[b.len() - 1] || (b[0] != b'"' && b[0] != b'\'') {
        return None;
    }
    let inner = &b[1..b.len() - 1];
    let mut out = Vec::new();
    let mut i = 0;
    while i < inner.len() {
        if inner[i] == b'\\' && i + 1 < inner.len() {
            i += 1;
            let c = inner[i];
            match c {
                b'\'' | b'"' | b'?' | b'\\' => out.push(c),
                b'0' => out.push(0),
                b'a' => out.push(7),
                b'b' => out.push(8),
                b'f' => out.push(12),
                b'n' => out.push(b'\n'),
                b'r' => out.push(b'\r'),
                b't' => out.push(b'\t'),
                b'v' => out.push(11),
                b'x' => {
                    let mut v = 0u8;
                    let mut n = 0;
                    while n < 2 && i + 1 < inner.len() && inner[i + 1].is_ascii_hexdigit() {
                        i += 1;
                        v = v * 16 + (inner[i] as char).to_digit(16).unwrap_or(0) as u8;
                        n += 1;
                    }
                    out.push(v);
                }
                _ => out.push(c),
            }
        } else {
            out.push(inner[i]);
        }
        i += 1;
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}

/// `struct cf_def`
#[derive(Clone, Debug)]
struct Def {
    name: Token,
    params: Vec<Token>,
    tokens: Vec<Token>,
    macro_: bool,
}

struct MacroParam {
    name: Rc<str>,
    tokens: Vec<Token>,
}

/// Lecture des fichiers inclus (`os_fopen` + `os_fread_utf8`).
pub type Reader<'a> = &'a dyn Fn(&str) -> Option<String>;

/// `struct cf_preprocessor`
pub struct Pre<'a> {
    defines: Vec<Rc<Def>>,
    deps: Vec<(String, Rc<Vec<Token>>)>,
    pub out: Vec<Token>,
    ignore: bool,
    pub errors: Vec<Message>,
    file: String,
    read: Reader<'a>,
}

fn space(base: Option<&Token>, file: &Rc<str>) -> Token {
    match base {
        Some(b) => Token { kind: Kind::SpaceTab, text: Rc::from(" "), file: b.file.clone(), row: b.row, col: b.col },
        None => Token { kind: Kind::SpaceTab, text: Rc::from(" "), file: file.clone(), row: 1, col: 1 },
    }
}

fn end_token(file: &Rc<str>) -> Token {
    Token::none(file, 0, 0)
}

/// `next_token` : les espaces sont passés (jamais les retours à la ligne).
fn next_token(t: &[Token], i: &mut usize) -> bool {
    if t[*i].kind != Kind::None {
        *i += 1;
    }
    while t[*i].kind == Kind::SpaceTab {
        *i += 1;
    }
    t[*i].kind != Kind::None
}

fn go_to_newline(t: &[Token], i: &mut usize) -> bool {
    while t[*i].kind != Kind::Newline && t[*i].kind != Kind::None {
        *i += 1;
    }
    t[*i].kind != Kind::None
}

/// `sscanf("%i")` : décimal, `0x` hexadécimal ou `0` octal.
fn scan_int(s: &str) -> Option<i32> {
    let b = s.as_bytes();
    let (neg, b) = match b.first() {
        Some(b'-') => (true, &b[1..]),
        Some(b'+') => (false, &b[1..]),
        _ => (false, b),
    };
    let (radix, digits): (u32, &[u8]) = if b.len() > 1 && b[0] == b'0' && (b[1] == b'x' || b[1] == b'X') {
        (16, &b[2..])
    } else if b.len() > 1 && b[0] == b'0' {
        (8, &b[1..])
    } else {
        (10, b)
    };
    let n = digits.iter().take_while(|c| (**c as char).is_digit(radix)).count();
    if n == 0 {
        return if radix == 8 { Some(0) } else { None };
    }
    let v = i64::from_str_radix(std::str::from_utf8(&digits[..n]).ok()?, radix).ok()?;
    Some((if neg { -v } else { v }) as i32)
}

impl<'a> Pre<'a> {
    pub fn new(file: &str, read: Reader<'a>) -> Self {
        Pre {
            defines: Vec::new(),
            deps: Vec::new(),
            out: Vec::new(),
            ignore: false,
            errors: Vec::new(),
            file: file.to_owned(),
            read,
        }
    }

    /// `cf_preprocessor_add_def` d'un nom sans valeur (`gs_preprocessor_name`).
    pub fn add_name(&mut self, name: &str) {
        let f: Rc<str> = Rc::from(self.file.as_str());
        let name = Token { kind: Kind::Name, text: Rc::from(name), file: f.clone(), row: 0, col: 0 };
        self.defines.push(Rc::new(Def { name, params: Vec::new(), tokens: vec![end_token(&f)], macro_: false }));
    }

    fn err(&mut self, t: &Token, msg: &str, v: Option<&str>) {
        let text = match v {
            Some(v) => fmt(msg, v),
            None => msg.to_owned(),
        };
        self.errors.push(Message { file: t.file.clone(), row: t.row, col: t.col, text, level: Level::Error });
    }

    /// `cf_preprocess`
    pub fn run(&mut self, toks: &[Token]) {
        let mut i = 0;
        self.tokens(toks, false, &mut i);
        self.out.push(toks[i].clone());
    }

    fn def(&self, name: &str) -> Option<Rc<Def>> {
        self.defines.iter().find(|d| &*d.name.text == name).cloned()
    }

    /// `cf_preprocess_get_def_value`
    fn def_value(&self, name: &str) -> Option<i32> {
        let d = self.def(name)?;
        if d.macro_ {
            return None;
        }
        for t in &d.tokens {
            if t.kind == Kind::SpaceTab {
                continue;
            }
            if t.kind == Kind::Num
                && let Some(v) = scan_int(&t.text)
            {
                return Some(v);
            }
            if t.kind == Kind::Name
                && let Some(v) = self.def_value(&t.text)
            {
                return Some(v);
            }
            return None;
        }
        None
    }

    /// `cf_preprocess_tokens`
    fn tokens(&mut self, t: &[Token], if_block: bool, i: &mut usize) {
        let mut newline = true;
        let mut pp_line = if_block;
        while t[*i].kind != Kind::None {
            let k = t[*i].kind;
            if k != Kind::SpaceTab && k != Kind::Newline {
                if pp_line {
                    let tok = t[*i].clone();
                    self.err(&tok, "Unexpected token after preprocessor, expected newline", None);
                    if !go_to_newline(t, i) {
                        break;
                    }
                }
                if newline && t[*i].first() == b'#' {
                    next_token(t, i);
                    pp_line = true;
                    if !self.directive(t, if_block, i) {
                        break;
                    }
                    continue;
                }
                newline = false;
            }
            if t[*i].kind == Kind::Newline {
                newline = true;
                pp_line = false;
            } else if t[*i].kind == Kind::None {
                break;
            }
            let mut out = std::mem::take(&mut self.out);
            self.add_token(&mut out, t, i, None, None);
            self.out = out;
        }
    }

    /// `cf_preprocessor`
    fn directive(&mut self, t: &[Token], if_block: bool, i: &mut usize) -> bool {
        let cur = t[*i].clone();
        match &*cur.text {
            "include" => self.include(t, i),
            "define" => self.define(t, i),
            "undef" => self.undef(t, i),
            "ifdef" => self.ifdef(t, false, i),
            "ifndef" => self.ifdef(t, true, i),
            "if" => self.if_(t, i),
            "else" | "elif" | "endif" => {
                if !if_block {
                    self.err(&cur, "#$1 outside of #if/#ifdef/#ifndef block", Some(&cur.text));
                    *i += 1;
                    return true;
                }
                return false;
            }
            _ => {
                if cur.kind != Kind::Newline && cur.kind != Kind::None {
                    *i += 1;
                }
            }
        }
        true
    }

    fn include(&mut self, t: &[Token], i: &mut usize) {
        if self.ignore {
            go_to_newline(t, i);
            return;
        }
        next_token(t, i);
        let cur = t[*i].clone();
        if cur.kind != Kind::Str {
            self.err(&cur, "Expected $1", Some("string"));
            go_to_newline(t, i);
            return;
        }
        let s = &cur.text;
        let sys = s.len() >= 2 && s.starts_with('<') && s.ends_with('>');
        let loc = s.len() >= 2 && s.starts_with('"') && s.ends_with('"');
        if loc {
            self.include_file(&cur);
        } else if !sys {
            self.err(&cur, "Invalid or incomplete string", None);
            go_to_newline(t, i);
            return;
        }
        *i += 1;
    }

    /// `cf_include_file` : chemin relatif au fichier qui inclut.
    fn include_file(&mut self, tok: &Token) {
        let mut path = tok.text[1..tok.text.len() - 1].to_owned();
        if let Some(p) = tok.file.rfind('/') {
            path.insert_str(0, &tok.file[..=p]);
        }
        if let Some((_, toks)) = self.deps.iter().find(|(f, _)| *f == path) {
            let toks = toks.clone();
            let mut j = 0;
            self.tokens(&toks, false, &mut j);
            return;
        }
        let Some(data) = (self.read)(&path) else {
            self.err(tok, "Could not open file '$1'", Some(&tok.text));
            return;
        };
        let (toks, _) = lex(&data, &path);
        let toks = Rc::new(toks);
        let mut j = 0;
        self.tokens(&toks, false, &mut j);
        self.deps.push((path, toks));
    }

    fn define(&mut self, t: &[Token], i: &mut usize) {
        if self.ignore {
            go_to_newline(t, i);
            return;
        }
        next_token(t, i);
        let cur = t[*i].clone();
        if cur.kind != Kind::Name {
            self.err(&cur, "Expected $1", Some("identifier"));
            go_to_newline(t, i);
            return;
        }
        let f: Rc<str> = Rc::from(self.file.as_str());
        let mut def = Def { name: cur, params: Vec::new(), tokens: vec![space(None, &f)], macro_: false };
        if next_token(t, i) {
            if t[*i].first() == b'(' {
                // `cf_preprocess_macro_params`
                def.macro_ = true;
                loop {
                    next_token(t, i);
                    if t[*i].kind != Kind::Name {
                        let tok = t[*i].clone();
                        self.err(&tok, "Expected $1", Some("identifier"));
                        go_to_newline(t, i);
                        return;
                    }
                    def.params.push(t[*i].clone());
                    next_token(t, i);
                    let c = t[*i].first();
                    if t[*i].kind != Kind::Other || (c != b',' && c != b')') {
                        let tok = t[*i].clone();
                        self.err(&tok, "Expected $1", Some("',' or ')'"));
                        go_to_newline(t, i);
                        return;
                    }
                    if c == b')' {
                        break;
                    }
                }
                next_token(t, i);
            }
            while t[*i].kind != Kind::Newline && t[*i].kind != Kind::None {
                def.tokens.push(t[*i].clone());
                *i += 1;
            }
        }
        def.tokens.push(end_token(&f));
        def.tokens.push(space(None, &f));
        self.defines.push(Rc::new(def));
    }

    fn undef(&mut self, t: &[Token], i: &mut usize) {
        if self.ignore {
            go_to_newline(t, i);
            return;
        }
        next_token(t, i);
        let cur = t[*i].clone();
        if cur.kind != Kind::Name {
            self.err(&cur, "Expected $1", Some("identifier"));
            go_to_newline(t, i);
            return;
        }
        if let Some(p) = self.defines.iter().position(|d| d.name.text == cur.text) {
            self.defines.remove(p);
        }
        *i += 1;
    }

    /// `cf_preprocess_subblock`
    fn subblock(&mut self, t: &[Token], ignore: bool, i: &mut usize) -> bool {
        if !next_token(t, i) {
            return false;
        }
        if !self.ignore {
            self.ignore = ignore;
            self.tokens(t, true, i);
            self.ignore = false;
        } else {
            self.tokens(t, true, i);
        }
        let eof = t[*i].kind == Kind::None;
        if eof {
            let tok = t[*i].clone();
            self.err(&tok, "Unexpected end of file before #endif", None);
        }
        !eof
    }

    fn value_of(&self, tok: &Token) -> Option<i32> {
        if tok.kind == Kind::Name
            && let Some(v) = self.def_value(&tok.text)
        {
            return Some(v);
        }
        if tok.kind == Kind::Num {
            return scan_int(&tok.text);
        }
        None
    }

    fn if_(&mut self, t: &[Token], i: &mut usize) {
        next_token(t, i);
        let Some(a) = self.value_of(&t[*i]) else {
            let tok = t[*i].clone();
            self.err(&tok, "Expected $1", Some("identifier or number"));
            go_to_newline(t, i);
            return;
        };
        next_token(t, i);
        let is_true;
        if t[*i].kind == Kind::Newline {
            is_true = a != 0;
            *i -= 1;
        } else {
            if t[*i].kind != Kind::Other {
                let tok = t[*i].clone();
                self.err(&tok, "Expected $1", Some("comparator"));
                go_to_newline(t, i);
                return;
            }
            let mut cmp = t[*i].text.to_string();
            *i += 1;
            while t[*i].kind == Kind::Other {
                cmp.push_str(&t[*i].text);
                *i += 1;
            }
            *i -= 1;
            next_token(t, i);
            let Some(b) = self.value_of(&t[*i]) else {
                let tok = t[*i].clone();
                self.err(&tok, "Expected $1", Some("identifier or number"));
                go_to_newline(t, i);
                return;
            };
            is_true = match cmp.as_str() {
                "==" => a == b,
                ">=" => a >= b,
                "<=" => a <= b,
                "!=" => a != b,
                "<" => a < b,
                ">" => a > b,
                _ => {
                    let tok = t[*i].clone();
                    self.err(&tok, "Expected $1", Some("comparator"));
                    go_to_newline(t, i);
                    return;
                }
            };
        }
        self.branches(t, is_true, i);
    }

    fn branches(&mut self, t: &[Token], is_true: bool, i: &mut usize) {
        if !self.subblock(t, !is_true, i) {
            return;
        }
        if t[*i].is("else") {
            if !self.subblock(t, is_true, i) {
                return;
            }
        } else if t[*i].is("elif") {
            if is_true {
                if !self.subblock(t, is_true, i) {
                    return;
                }
            } else {
                self.if_(t, i);
                return;
            }
        }
        *i += 1;
    }

    fn ifdef(&mut self, t: &[Token], ifnot: bool, i: &mut usize) {
        next_token(t, i);
        if t[*i].kind != Kind::Name {
            let tok = t[*i].clone();
            self.err(&tok, "Expected $1", Some("identifier"));
            go_to_newline(t, i);
            return;
        }
        let is_true = self.def(&t[*i].text).is_none() == ifnot;
        self.branches(t, is_true, i);
    }

    /// `cf_preprocess_addtoken`
    fn add_token(
        &mut self,
        dst: &mut Vec<Token>,
        t: &[Token],
        i: &mut usize,
        base: Option<&Token>,
        params: Option<&[MacroParam]>,
    ) {
        if self.ignore {
            *i += 1;
            return;
        }
        let cur = &t[*i];
        let base = base.cloned().unwrap_or_else(|| cur.clone());
        if cur.kind == Kind::Name {
            if let Some(p) = params.and_then(|ps| ps.iter().find(|p| p.name == cur.text)) {
                let toks = p.tokens.clone();
                let mut j = 0;
                while toks[j].kind != Kind::None {
                    self.add_token(dst, &toks, &mut j, Some(&base), None);
                }
                *i += 1;
                return;
            }
            if let Some(def) = self.def(&cur.text) {
                self.unwrap_define(dst, t, i, &base, &def, params);
                return;
            }
        }
        dst.push(cur.clone());
        *i += 1;
    }

    /// `cf_preprocess_unwrap_define`
    fn unwrap_define(
        &mut self,
        dst: &mut Vec<Token>,
        t: &[Token],
        i: &mut usize,
        base: &Token,
        def: &Def,
        cur: Option<&[MacroParam]>,
    ) {
        let mut np: Vec<MacroParam> = Vec::new();
        if def.macro_ {
            self.save_macro_params(t, i, def, base, cur, &mut np);
        }
        let mut j = 0;
        while def.tokens[j].kind != Kind::None {
            self.add_token(dst, &def.tokens, &mut j, Some(base), Some(&np));
        }
        *i += 1;
    }

    /// `cf_preprocess_save_macro_params`
    fn save_macro_params(
        &mut self,
        t: &[Token],
        i: &mut usize,
        def: &Def,
        base: &Token,
        cur: Option<&[MacroParam]>,
        dst: &mut Vec<MacroParam>,
    ) {
        let f: Rc<str> = Rc::from(self.file.as_str());
        next_token(t, i);
        if t[*i].kind != Kind::Other || t[*i].first() != b'(' {
            let tok = t[*i].clone();
            self.err(&tok, "Expected $1", Some("'('"));
            return;
        }
        let mut count = 0usize;
        loop {
            *i += 1;
            count += 1;
            // `cf_preprocess_save_macro_param`
            let mut toks = vec![space(Some(base), &f)];
            let mut braces = 0;
            while t[*i].kind != Kind::None {
                let c = t[*i].first();
                if c == b'(' {
                    braces += 1;
                } else if c == b')' {
                    if braces > 0 {
                        braces -= 1;
                    } else {
                        break;
                    }
                } else if c == b',' && braces == 0 {
                    break;
                }
                self.add_token(&mut toks, t, i, Some(base), cur);
            }
            if t[*i].kind == Kind::None {
                let tok = t[*i].clone();
                self.err(&tok, "Unexpected end of file", None);
            }
            toks.push(space(Some(base), &f));
            toks.push(end_token(&f));
            let c = t[*i].first();
            if t[*i].kind != Kind::Other || (c != b',' && c != b')') {
                let tok = t[*i].clone();
                self.err(&tok, "Expected $1", Some("',' or ')'"));
                return;
            }
            let white = toks.iter().all(|x| matches!(x.kind, Kind::None | Kind::SpaceTab | Kind::Newline));
            if white && count == 1 && def.params.is_empty() && c == b')' {
                break;
            }
            if count <= def.params.len() {
                dst.push(MacroParam { name: def.params[count - 1].text.clone(), tokens: toks });
            }
            if c == b')' {
                break;
            }
        }
        if count != def.params.len() {
            let tok = t[*i].clone();
            self.err(&tok, "Mismatching number of macro parameters", None);
        }
    }
}
