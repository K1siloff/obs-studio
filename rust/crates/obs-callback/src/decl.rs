//! Déclarations de signaux et de procédures (`callback/decl.c`).
//!
//! Une déclaration ressemble à un prototype C :
//! `"void volume(ptr source, in out float volume)"`. libobs la découpe avec
//! son lexer « C » (`util/cf-lexer.c`) puis la lit avec `cf-parser`. Ce
//! module reproduit les deux, y compris leurs particularités, pour accepter
//! et refuser exactement les mêmes chaînes :
//!
//! - une virgule finale est acceptée : `void f(int a,)` ;
//! - après un paramètre, s'il manque la virgule et qu'aucune virgule ne
//!   suit, le reste est ignoré sans erreur : `void f(int out int x)` donne
//!   un seul paramètre nommé `out` (c'est le cas du vrai signal
//!   `audio_sync` de libobs) ;
//! - tout ce qui suit la parenthèse fermante est ignoré ;
//! - un espace ou un commentaire en tête de chaîne la rend invalide.
//!
//! Différences :
//! - les directives de préprocesseur (`#define`…) en début de ligne ne sont
//!   pas interprétées ; la déclaration est refusée. Aucune déclaration
//!   réelle n'en contient ;
//! - deux défauts du C sont corrigés : si le premier mot n'est pas un nom,
//!   `parse_decl_string` lit une `strref` non initialisée, et si le nom de
//!   fonction n'en est pas un mais qu'une `(` suit, il appelle `strcmp` sur
//!   un pointeur nul (plantage). Ici ces chaînes sont simplement refusées
//!   (voir [`crashes_libobs`]).

use std::fmt;

/// Type d'un paramètre (`enum call_param_type`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ParamType {
    Void,
    Int,
    Float,
    Bool,
    Ptr,
    String,
}

impl ParamType {
    /// Valeur numérique de l'énumération C.
    pub fn to_int(self) -> u32 {
        match self {
            ParamType::Void => 0,
            ParamType::Int => 1,
            ParamType::Float => 2,
            ParamType::Bool => 3,
            ParamType::Ptr => 4,
            ParamType::String => 5,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ParamType::Void => "void",
            ParamType::Int => "int",
            ParamType::Float => "float",
            ParamType::Bool => "bool",
            ParamType::Ptr => "ptr",
            ParamType::String => "string",
        }
    }

    fn parse(s: &[u8], is_return: bool) -> Option<Self> {
        Some(match s {
            b"int" => ParamType::Int,
            b"float" => ParamType::Float,
            b"bool" => ParamType::Bool,
            b"ptr" => ParamType::Ptr,
            b"string" => ParamType::String,
            b"void" if is_return => ParamType::Void,
            _ => return None,
        })
    }
}

/// Paramètre en entrée (`CALL_PARAM_IN`).
pub const PARAM_IN: u32 = 1 << 0;
/// Paramètre en sortie (`CALL_PARAM_OUT`).
pub const PARAM_OUT: u32 = 1 << 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclParam {
    pub name: String,
    pub ty: ParamType,
    /// Combinaison de [`PARAM_IN`] et [`PARAM_OUT`].
    pub flags: u32,
}

/// Déclaration analysée (`struct decl_info`). Si le type de retour n'est
/// pas `void`, un dernier paramètre `return` en sortie est ajouté, comme en C.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclInfo {
    pub name: String,
    pub params: Vec<DeclParam>,
}

impl fmt::Display for DeclInfo {
    /// Forme canonique, utilisée par les tests de parité :
    /// `nom(type:drapeaux:paramètre,…)`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}(", self.name)?;
        for (i, p) in self.params.iter().enumerate() {
            if i > 0 {
                f.write_str(",")?;
            }
            write!(f, "{}:{}:{}", p.ty.to_int(), p.flags, p.name)?;
        }
        f.write_str(")")
    }
}

/// Erreur d'analyse : libobs ne donne pas plus de détail à l'appelant
/// (le message part dans le journal).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclError {
    pub message: &'static str,
}

impl fmt::Display for DeclError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message)
    }
}

impl std::error::Error for DeclError {}

fn err<T>(message: &'static str) -> Result<T, DeclError> {
    Err(DeclError { message })
}

/// `parse_decl_string`
pub fn parse_decl(decl: &str) -> Result<DeclInfo, DeclError> {
    let (tokens, buf) =
        lex(decl.as_bytes()).ok_or(DeclError { message: "déclaration vide ou commentaire non fermé" })?;
    if has_preprocessor_line(&tokens, &buf) {
        return err("directive de préprocesseur non prise en charge");
    }
    Parser { t: &tokens, buf: &buf, cur: 0 }.decl()
}

/// Vrai si `parse_decl_string` de libobs aurait un comportement indéfini
/// sur cette chaîne (lecture non initialisée ou pointeur nul). Sert aux
/// tests de parité, qui ne peuvent pas appeler le C sur ces cas.
#[doc(hidden)]
pub fn crashes_libobs(decl: &str) -> bool {
    let Some((tokens, buf)) = lex(decl.as_bytes()) else { return false };
    if has_preprocessor_line(&tokens, &buf) || tokens[0].kind != Kind::Name {
        return true;
    }
    let mut p = Parser { t: &tokens, buf: &buf, cur: 0 };
    p.next() && p.tok().kind != Kind::Name && p.go_to("(")
}

// --------------------------------------------------------------- lexer

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    None,
    Name,
    Num,
    SpaceTab,
    Newline,
    String,
    Other,
}

/// Jeton : son texte, après fusion des lignes coupées par `\` (le `str`
/// du C), est la plage `start..end` du tampon commun.
#[derive(Clone, Copy, Debug)]
struct Token {
    kind: Kind,
    start: u32,
    end: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Base {
    None,
    Alpha,
    Digit,
    White,
    Other,
}

fn char_type(c: u8) -> Base {
    match c {
        b' ' | b'\r' | b'\t' | b'\n' => Base::White,
        b'0'..=b'9' => Base::Digit,
        b'a'..=b'z' | b'A'..=b'Z' => Base::Alpha,
        _ => Base::Other,
    }
}

fn is_newline(c: u8) -> bool {
    c == b'\r' || c == b'\n'
}

fn is_space_or_tab(c: u8) -> bool {
    c == b' ' || c == b'\t'
}

/// Octet à la position `i`, 0 au-delà de la fin (comme la chaîne C).
fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

fn newline_size(s: &[u8], i: usize) -> usize {
    let (a, b) = (at(s, i), at(s, i + 1));
    if (a == b'\r' && b == b'\n') || (a == b'\n' && b == b'\r') { 2 } else { 1 }
}

fn is_splice(s: &[u8], i: usize) -> bool {
    at(s, i) == b'\\' && is_newline(at(s, i + 1))
}

fn pass_splices(s: &[u8], i: &mut usize) {
    while is_splice(s, *i) {
        *i += 1 + newline_size(s, *i + 1);
    }
}

/// `lexer_getbasetoken` sans ignorer les blancs : une suite de lettres ou
/// de chiffres, ou bien un seul autre caractère (`\r\n` compte pour un).
fn base_token(s: &[u8], pos: &mut usize) -> Option<(usize, usize, Base)> {
    let start = *pos;
    let c = at(s, start);
    if c == 0 {
        return None;
    }
    let ty = char_type(c);
    let mut end = start + 1;
    match ty {
        Base::Alpha | Base::Digit => {
            while at(s, end) != 0 && char_type(at(s, end)) == ty {
                end += 1;
            }
        }
        _ => {
            if is_newline(c) && newline_size(s, start) == 2 {
                end += 1;
            }
        }
    }
    *pos = end;
    Some((start, end, ty))
}

/// `cf_is_token_break` (peut transformer `.` suivi d'un chiffre en nombre).
fn is_break(start: &mut Base, start_char: u8, tok: Base, tok_char: u8) -> bool {
    match *start {
        Base::Alpha => tok == Base::Other || tok == Base::White,
        Base::Digit => tok == Base::White || (tok == Base::Other && tok_char != b'.'),
        Base::White => !(is_space_or_tab(start_char) && is_space_or_tab(tok_char)),
        Base::Other => {
            if start_char == b'.' && tok == Base::Digit {
                *start = Base::Digit;
                false
            } else {
                true
            }
        }
        Base::None => true,
    }
}

/// `cf_lexer_lex` : `None` si la chaîne est vide ou si un commentaire
/// `/* … */` n'est pas fermé. Renvoie les jetons et le tampon de leurs textes.
fn lex(s: &[u8]) -> Option<(Vec<Token>, Vec<u8>)> {
    if s.is_empty() || s[0] == 0 {
        return None;
    }
    // La chaîne C s'arrête au premier octet nul.
    let s = &s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())];
    let mut pos = 0;
    let mut tokens = Vec::with_capacity(s.len() / 2 + 2);
    let mut text = Vec::with_capacity(s.len() + 1);
    let mut unexpected_eof = false;

    loop {
        let tok_start = text.len();
        let mut start = Base::None;
        let mut start_char = 0u8;
        let mut wrote = false;
        let mut done: Option<Kind> = None;

        while let Some((b, e, mut ty)) = base_token(s, &mut pos) {
            let c = s[b];
            if c == b'_' {
                ty = Base::Alpha;
            }
            if is_splice(s, b) {
                pos += newline_size(s, b + 1);
                continue;
            }
            if !wrote {
                // Commentaire : devient un espace.
                let mut o = b + 1;
                if c == b'/' {
                    pass_splices(s, &mut o);
                    let kind = at(s, o);
                    if kind == b'/' {
                        loop {
                            o += 1;
                            if at(s, o) == 0 || is_newline(at(s, o)) {
                                break;
                            }
                            pass_splices(s, &mut o);
                        }
                        pos = o;
                        text.push(b' ');
                        done = Some(Kind::SpaceTab);
                        break;
                    } else if kind == b'*' {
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
                        pos = o.min(s.len());
                        text.push(b' ');
                        done = Some(Kind::SpaceTab);
                        break;
                    }
                }
                // Chaîne entre guillemets ou apostrophes.
                if c == b'"' || c == b'\'' {
                    text.push(c);
                    let mut o = e;
                    let mut escaped = false;
                    while at(s, o) != 0 {
                        pass_splices(s, &mut o);
                        let ch = at(s, o);
                        if ch == c {
                            if !escaped {
                                text.push(ch);
                                o += 1;
                                break;
                            }
                        } else if is_newline(ch) {
                            break;
                        }
                        if ch == 0 {
                            break;
                        }
                        text.push(ch);
                        escaped = ch == b'\\';
                        o += 1;
                    }
                    pos = o;
                    done = Some(Kind::String);
                    break;
                }
                start = ty;
                start_char = c;
                wrote = true;
            } else if is_break(&mut start, start_char, ty, c) {
                pos = b;
                break;
            }
            text.extend_from_slice(&s[b..e]);
        }

        let kind = match done {
            Some(k) => k,
            None if wrote => match start {
                Base::Alpha => Kind::Name,
                Base::Digit => Kind::Num,
                Base::White if is_newline(text[tok_start]) => Kind::Newline,
                Base::White => Kind::SpaceTab,
                _ => Kind::Other,
            },
            None => break,
        };
        tokens.push(Token { kind, start: tok_start as u32, end: text.len() as u32 });
    }

    let end = text.len() as u32;
    tokens.push(Token { kind: Kind::None, start: end, end });
    (!unexpected_eof).then_some((tokens, text))
}

/// Le préprocesseur traite un `#` placé en tête de ligne.
fn has_preprocessor_line(tokens: &[Token], buf: &[u8]) -> bool {
    let mut newline = true;
    for t in tokens {
        match t.kind {
            Kind::Newline => newline = true,
            Kind::SpaceTab | Kind::None => {}
            _ => {
                if newline && t.start < t.end && buf[t.start as usize] == b'#' {
                    return true;
                }
                newline = false;
            }
        }
    }
    false
}

// -------------------------------------------------------------- parser

const RESERVED: [&[u8]; 7] = [b"int", b"float", b"bool", b"ptr", b"string", b"void", b"return"];

fn owned(s: &[u8]) -> String {
    String::from_utf8_lossy(s).into_owned()
}

struct Parser<'a> {
    t: &'a [Token],
    buf: &'a [u8],
    cur: usize,
}

impl<'a> Parser<'a> {
    fn tok(&self) -> Token {
        self.t[self.cur]
    }

    fn text(&self) -> &'a [u8] {
        let t = self.tok();
        &self.buf[t.start as usize..t.end as usize]
    }

    /// Premier octet du jeton (0 pour la fin, comme la chaîne C).
    fn first(&self) -> u8 {
        self.text().first().copied().unwrap_or(0)
    }

    fn is(&self, s: &str) -> bool {
        self.text() == s.as_bytes()
    }

    /// `cf_next_token`
    fn next(&mut self) -> bool {
        if !matches!(self.tok().kind, Kind::SpaceTab | Kind::Newline | Kind::None) {
            self.cur += 1;
        }
        while matches!(self.tok().kind, Kind::SpaceTab | Kind::Newline) {
            self.cur += 1;
        }
        self.tok().kind != Kind::None
    }

    /// `cf_next_valid_token`
    fn next_valid(&mut self) -> Result<(), DeclError> {
        if self.next() { Ok(()) } else { err("fin de texte inattendue") }
    }

    /// `cf_peek_valid_token`
    fn peek_valid(&mut self) -> Result<Kind, DeclError> {
        let saved = self.cur;
        let ok = self.next();
        let kind = self.tok().kind;
        self.cur = saved;
        if ok { Ok(kind) } else { err("fin de texte inattendue") }
    }

    /// `cf_pass_pair`
    fn pass_pair(&mut self, open: u8, close: u8) -> bool {
        if self.tok().kind != Kind::Other || self.first() != open {
            return self.tok().kind != Kind::None;
        }
        self.cur += 1;
        while self.tok().kind != Kind::None {
            let c = self.first();
            if c == open {
                if !self.pass_pair(open, close) {
                    break;
                }
                continue;
            } else if c == close {
                self.cur += 1;
                return true;
            }
            self.cur += 1;
        }
        false
    }

    /// `cf_go_to_token`
    fn go_to(&mut self, s: &str) -> bool {
        while self.next() {
            if self.is(s) {
                return true;
            } else if self.first() == b'{' && !self.pass_pair(b'{', b'}') {
                break;
            }
        }
        false
    }

    /// `cf_next_name_ref` / `cf_next_name` (la reprise après erreur n'a
    /// pas d'effet sur le résultat : toute erreur fait échouer).
    fn next_name(&mut self, what: &'static str) -> Result<&'a [u8], DeclError> {
        self.next_valid()?;
        if self.tok().kind != Kind::Name {
            return err(what);
        }
        Ok(self.text())
    }

    fn decl(mut self) -> Result<DeclInfo, DeclError> {
        if self.tok().kind != Kind::Name {
            return err("type de retour attendu");
        }
        let ret = ParamType::parse(self.text(), true).ok_or(DeclError { message: "type de retour inconnu" })?;

        let name = self.next_name("nom de fonction attendu")?;
        if RESERVED.contains(&name) {
            return err("nom réservé");
        }
        let name = owned(name);

        if !self.next() || !self.is("(") {
            return err("« ( » attendue");
        }

        let mut params = Vec::with_capacity(4);
        self.params(&mut params)?;

        if ret != ParamType::Void {
            params.push(DeclParam { name: "return".into(), ty: ret, flags: PARAM_OUT });
        }
        Ok(DeclInfo { name, params })
    }

    fn param(&mut self, params: &mut Vec<DeclParam>) -> Result<(), DeclError> {
        const TYPE_OR_STORAGE: &str = "type ou spécificateur attendu";
        let mut flags = 0;
        let mut word = self.next_name(TYPE_OR_STORAGE)?;
        loop {
            let bit = match word {
                b"in" => PARAM_IN,
                b"out" => PARAM_OUT,
                _ => break,
            };
            if flags & bit != 0 {
                return err("spécificateur déjà présent");
            }
            flags |= bit;
            word = self.next_name(TYPE_OR_STORAGE)?;
        }
        if flags == 0 {
            flags = PARAM_IN;
        }
        let ty = ParamType::parse(word, false).ok_or(DeclError { message: "type attendu" })?;
        let name = self.next_name("nom de paramètre attendu")?;
        if params.iter().any(|p| p.name.as_bytes() == name) {
            return err("nom de paramètre en double");
        }
        if RESERVED.contains(&name) {
            return err("nom réservé");
        }
        params.push(DeclParam { name: owned(name), ty, flags });
        Ok(())
    }

    /// Toute erreur relevée par le C (`cf_adderror`) fait échouer la
    /// déclaration, d'où `Err` ; un `Ok` peut arrêter l'analyse plus tôt.
    fn params(&mut self, params: &mut Vec<DeclParam>) -> Result<(), DeclError> {
        let mut peek = self.peek_valid()?;
        while peek == Kind::Name {
            self.param(params)?;
            self.next_valid()?;
            if self.is(")") {
                break;
            }
            if !self.is(",") {
                // `cf_token_should_be(",", ",", NULL)` : s'il n'y a plus de
                // virgule, fin sans erreur ; sinon erreur.
                return if self.go_to(",") { err("« , » attendue") } else { Ok(()) };
            }
            peek = self.peek_valid()?;
        }
        if !self.is(")") && (!self.next() || !self.is(")")) {
            return err("« ) » attendue");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canon(s: &str) -> String {
        parse_decl(s).map_or_else(|_| "ÉCHEC".into(), |d| d.to_string())
    }

    #[test]
    fn declarations_reelles() {
        assert_eq!(canon("void volume(ptr source, in out float volume)"), "volume(4:1:source,2:3:volume)");
        assert_eq!(canon("void destroy(ptr source)"), "destroy(4:1:source)");
        assert_eq!(canon("void current_index(out int current_index)"), "current_index(1:2:current_index)");
        assert_eq!(canon("int get_count()"), "get_count(1:2:return)");
        // Le vrai signal `audio_sync` d'OBS : « int out int offset » donne
        // un paramètre nommé « out », le reste est ignoré.
        assert_eq!(canon("void audio_sync(ptr source, int out int offset)"), "audio_sync(4:1:source,1:1:out)");
    }

    #[test]
    fn particularites_du_parseur_c() {
        assert_eq!(canon("void f(int a,)"), "f(1:1:a)");
        assert_eq!(canon("void f()"), "f()");
        assert_eq!(canon("void f() trailing junk"), "f()");
        assert_eq!(canon("void f(int a b {,} c)"), "f(1:1:a)");
        assert_eq!(canon("void f(int a b, c)"), "ÉCHEC");
        assert_eq!(canon(" void f()"), "ÉCHEC");
        assert_eq!(canon("void f("), "ÉCHEC");
        assert_eq!(canon("void f(in in int a)"), "ÉCHEC");
        assert_eq!(canon("void f(int a, int a)"), "ÉCHEC");
        assert_eq!(canon("void f(int return)"), "ÉCHEC");
        assert_eq!(canon("void int()"), "ÉCHEC");
        assert_eq!(canon("void f(void a)"), "ÉCHEC");
        assert_eq!(canon(""), "ÉCHEC");
        assert_eq!(canon("void f(/* commentaire */ int a)"), "f(1:1:a)");
        assert_eq!(canon("void f(int a) /* non fermé"), "ÉCHEC");
        assert_eq!(canon("void f(i\\\nnt a)"), "f(1:1:a)");
        assert_eq!(canon("void f(int _a1)"), "f(1:1:_a1)");
        assert_eq!(canon("void f(int 1a)"), "ÉCHEC");
        assert_eq!(canon("#define X\nvoid f()"), "ÉCHEC");
    }
}
