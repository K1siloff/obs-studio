//! « Convert Shader » d'obs-shaderfilter 2.6.1 (`shader_filter_convert`) :
//! un shader GLSL (Shadertoy, GLSL Sandbox, LÖVE) réécrit en HLSL d'OBS,
//! par les mêmes remplacements de texte, dans le même ordre.
//!
//! Le C travaille sur un `struct dstr` avec des pointeurs qu'il garde
//! parfois après une insertion : ils sont repris ici comme des positions
//! dans le texte (ce que fait le C tant que le tampon n'est pas déplacé),
//! et une lecture hors du texte donne l'octet nul.

/// Texte en cours de conversion (`struct dstr`).
struct D {
    a: Vec<u8>,
}

impl D {
    /// `*(array + i)`
    fn at(&self, i: isize) -> u8 {
        if i < 0 { 0 } else { self.a.get(i as usize).copied().unwrap_or(0) }
    }

    /// `*(array + i) = c`
    fn put(&mut self, i: isize, c: u8) {
        if i >= 0 && (i as usize) < self.a.len() {
            self.a[i as usize] = c;
        }
    }

    fn len(&self) -> isize {
        self.a.len() as isize
    }

    /// `strstr(array + from, pat)`
    fn find(&self, from: isize, pat: &[u8]) -> Option<isize> {
        if from < 0 || from > self.len() {
            return None;
        }
        let from = from as usize;
        if pat.is_empty() {
            return Some(from as isize);
        }
        self.a[from..].windows(pat.len()).position(|w| w == pat).map(|i| (from + i) as isize)
    }

    /// `dstr_insert`
    fn insert(&mut self, idx: isize, s: &[u8]) {
        if s.is_empty() {
            return;
        }
        let i = idx.clamp(0, self.len()) as usize;
        self.a.splice(i..i, s.iter().copied());
    }

    /// `dstr_remove`
    fn remove(&mut self, idx: isize, count: isize) {
        if count <= 0 {
            return;
        }
        let i = idx.clamp(0, self.len()) as usize;
        let e = (i + count as usize).min(self.a.len());
        self.a.drain(i..e);
    }

    /// `dstr_replace` : toutes les occurrences, de gauche à droite, sans
    /// relire le texte remplacé.
    fn replace(&mut self, find: &[u8], rep: &[u8]) {
        if self.a.is_empty() || find.is_empty() {
            return;
        }
        let mut out = Vec::with_capacity(self.a.len());
        let mut i = 0;
        while i < self.a.len() {
            if self.a[i..].starts_with(find) {
                out.extend_from_slice(rep);
                i += find.len();
            } else {
                out.push(self.a[i]);
                i += 1;
            }
        }
        self.a = out;
    }

    /// `memcmp(pat, array + i, strlen(pat)) == 0`
    fn eq_at(&self, i: isize, pat: &[u8]) -> bool {
        i >= 0 && self.a.get(i as usize..i as usize + pat.len()) == Some(pat)
    }

    /// Octets de `[a, b[` (`dstr_ncat(&x, a, b - a)`).
    fn slice(&self, a: isize, b: isize) -> Vec<u8> {
        let a = a.clamp(0, self.len()) as usize;
        let b = b.clamp(0, self.len()) as usize;
        if b <= a { Vec::new() } else { self.a[a..b].to_vec() }
    }
}

fn is_var_char(ch: u8) -> bool {
    ch.is_ascii_alphanumeric() || ch == b'_'
}

fn blank(ch: u8) -> bool {
    ch == b' ' || ch == b'\t'
}

/// `convert_if_defined`
fn convert_if_defined(d: &mut D) {
    let mut pos = d.find(0, b"#if defined(");
    while let Some(p) = pos {
        let diff = p;
        let ch = d.find(diff + 12, b")\n");
        pos = d.find(diff + 12, b"#if defined(");
        if let Some(c) = ch
            && pos.is_none_or(|q| c < q)
        {
            d.put(c, b' ');
            d.remove(diff, 12);
            d.insert(diff, b"#ifdef ");
            pos = d.find(diff + 5, b"#if defined(");
        }
    }
}

/// `convert_atan` : `atan(y, x)` et `atan(y / x)` en `atan2`.
fn convert_atan(d: &mut D) {
    let mut pos = d.find(0, b"atan(");
    while let Some(p) = pos {
        if is_var_char(d.at(p - 1)) {
            pos = d.find(p + 5, b"atan(");
            continue;
        }
        let diff = p;
        let mut comma = d.find(p + 5, b",");
        let mut divide = d.find(p + 5, b"/");
        if comma.is_none() && divide.is_none() {
            return;
        }
        let mut depth = 0;
        let mut open = d.find(p + 5, b"(");
        let mut close = d.find(p + 5, b")");
        if close.is_none() {
            return;
        }
        loop {
            while let (Some(o), Some(c)) = (open, close) {
                if o >= c {
                    break;
                }
                depth += 1;
                open = d.find(o + 1, b"(");
            }
            while depth > 0 {
                let Some(c) = close else { break };
                if open.is_some_and(|o| c >= o) {
                    break;
                }
                depth -= 1;
                if depth == 0 && comma.is_none_or(|x| x < c) {
                    comma = d.find(c + 1, b",");
                }
                if depth == 0 && divide.is_none_or(|x| x < c) {
                    divide = d.find(c + 1, b"/");
                }
                if let (Some(x), Some(o)) = (comma, open)
                    && x > o
                    && x < c
                {
                    comma = None;
                }
                if let (Some(x), Some(o)) = (divide, open)
                    && x > o
                    && x < c
                {
                    divide = None;
                }
                open = d.find(c + 1, b"(");
                close = d.find(c + 1, b")");
            }
            if !(depth > 0 && close.is_some()) {
                break;
            }
        }
        if let (Some(c), Some(x)) = (close, comma)
            && x < c
            && open.is_none_or(|o| x < o)
        {
            d.insert(diff + 4, b"2");
        }
        if let (Some(c), Some(x)) = (close, divide)
            && x < c
            && open.is_none_or(|o| x < o)
        {
            d.put(x, b',');
            d.insert(diff + 4, b"2");
        }
        pos = d.find(diff + 5, b"atan(");
    }
}

/// `insert_begin_of_block`
fn insert_begin_of_block(d: &mut D, diff: isize, insert: &[u8]) {
    let mut depth = 0;
    let mut ch = diff;
    while ch > 0 && blank(d.at(ch)) {
        ch -= 1;
    }
    while ch > 0 {
        while !matches!(d.at(ch), b'=' | b'(' | b')' | b'+' | b'-' | b'/' | b'*' | b' ' | b'\t') && ch > 0 {
            ch -= 1;
        }
        match d.at(ch) {
            b'(' => {
                if depth == 0 {
                    d.insert(ch + 1, insert);
                    return;
                }
                ch -= 1;
                depth -= 1;
            }
            b')' => {
                ch -= 1;
                depth += 1;
            }
            b'=' => {
                d.insert(ch + 1, insert);
                return;
            }
            b'+' | b'-' | b'/' | b'*' | b' ' | b'\t' => {
                if depth == 0 {
                    d.insert(ch + 1, insert);
                    return;
                }
                ch -= 1;
            }
            _ => {}
        }
    }
}

/// `insert_end_of_block`
fn insert_end_of_block(d: &mut D, diff: isize, insert: &[u8]) {
    let mut depth = 0;
    let mut ch = diff;
    while blank(d.at(ch)) {
        ch += 1;
    }
    while d.at(ch) != 0 {
        while !matches!(d.at(ch), b';' | b'(' | b')' | b'+' | b'-' | b'/' | b'*' | b' ' | b'\t' | b',' | 0) {
            ch += 1;
        }
        match d.at(ch) {
            b'(' => {
                ch += 1;
                depth += 1;
            }
            b')' => {
                if depth == 0 {
                    d.insert(ch, insert);
                    return;
                }
                ch += 1;
                depth -= 1;
            }
            b';' => {
                d.insert(ch, insert);
                return;
            }
            b'+' | b'-' | b'/' | b'*' | b' ' | b'\t' | b',' => {
                if depth == 0 {
                    d.insert(ch, insert);
                    return;
                }
                ch += 1;
            }
            _ => {}
        }
    }
}

/// `x *= y` → `x = mul(x, y)` : texte inséré, position où reprendre.
fn mul_assign(d: &mut D, ch: isize) -> isize {
    let mut end = ch - 2;
    while blank(d.at(end)) && end > 0 {
        end -= 1;
    }
    let mut start = end;
    while (is_var_char(d.at(start)) || d.at(start) == b'.') && start > 0 {
        start -= 1;
    }
    start += 1;
    end += 1;
    let diff = ch - 1;
    let mut insert = b"= mul(".to_vec();
    insert.extend(d.slice(start, end));
    insert.push(b',');
    d.remove(diff, 2);
    d.insert(diff, &insert);
    let mut line_end = diff;
    while d.at(line_end) != b';' && d.at(line_end) != 0 {
        line_end += 1;
    }
    d.insert(line_end, b")");
    insert.len() as isize
}

/// `convert_mat_mul_var` : produits par une matrice nommée en `mul()`.
fn convert_mat_mul_var(d: &mut D, name: &[u8]) {
    let len = name.len() as isize;
    let mut pos = d.find(0, name);
    while let Some(p) = pos {
        if is_var_char(d.at(p - 1)) || is_var_char(d.at(p + len)) {
            pos = d.find(p + len, name);
            continue;
        }
        let diff = p;
        let mut ch = p + len;
        while blank(d.at(ch)) {
            ch += 1;
        }
        if d.at(ch) == b'*' && d.at(ch + 1) != b'=' {
            let diff3 = ch + 1;
            d.put(ch, b',');
            insert_end_of_block(d, diff3, b")");
            d.insert(diff, b"mul(");
            pos = d.find(diff + 4 + len, name);
            continue;
        }
        ch = p - 1;
        while blank(d.at(ch)) && ch > 0 {
            ch -= 1;
        }
        if d.at(ch) == b'=' && d.at(ch - 1) == b'*' {
            let diff = ch - 1;
            let n = mul_assign(d, ch);
            pos = d.find(diff + n + 1 + len, name);
            continue;
        } else if d.at(ch) == b'*' {
            let diff2 = ch - 1;
            d.put(ch, b',');
            insert_end_of_block(d, diff + len, b")");
            insert_begin_of_block(d, diff2, b"mul(");
            pos = d.find(diff + 4 + len, name);
            continue;
        }
        pos = d.find(diff + len, name);
    }
}

/// `convert_mat_mul`
fn convert_mat_mul(d: &mut D, var_type: &[u8]) {
    let len = var_type.len() as isize;
    let mut pos = d.find(0, var_type);
    while let Some(p) = pos {
        if is_var_char(d.at(p - 1)) {
            pos = d.find(p + len, var_type);
            continue;
        }
        let diff = p;
        let mut begin = p + len;
        if d.at(begin) == b'(' {
            let mut ch = p - 1;
            while blank(d.at(ch)) && ch > 0 {
                ch -= 1;
            }
            if d.at(ch) == b'=' && d.at(ch - 1) == b'*' {
                // Constructeur de matrice précédé de `*=`.
                let n = mul_assign(d, ch);
                pos = d.find(diff + n + len + 1, var_type);
                continue;
            } else if d.at(ch) == b'*' {
                // Constructeur de matrice précédé de `*`.
                let diff2 = ch - 1;
                d.put(ch, b',');
                insert_end_of_block(d, diff + len, b")");
                insert_begin_of_block(d, diff2, b"mul(");
                pos = d.find(diff + len + 4, var_type);
                continue;
            }
            let mut depth = 1;
            ch = begin + 1;
            while d.at(ch) != 0 {
                while !matches!(d.at(ch), b';' | b'(' | b')' | b'+' | b'-' | b'/' | b'*' | 0) {
                    ch += 1;
                }
                match d.at(ch) {
                    b'(' => {
                        ch += 1;
                        depth += 1;
                    }
                    b')' => {
                        if depth == 0 {
                            break;
                        }
                        ch += 1;
                        depth -= 1;
                    }
                    b'*' => {
                        if depth == 0 {
                            // Constructeur de matrice suivi de `*`.
                            d.put(ch, b',');
                            insert_end_of_block(d, ch + 1, b")");
                            d.insert(diff, b"mul(");
                            break;
                        }
                        ch += 1;
                    }
                    b';' => break,
                    _ if depth == 0 => break,
                    0 => {}
                    _ => ch += 1,
                }
            }
        }
        if !blank(d.at(begin)) {
            pos = d.find(p + len, var_type);
            continue;
        }
        while blank(d.at(begin)) {
            begin += 1;
        }
        if !is_var_char(d.at(begin)) {
            pos = d.find(p + len, var_type);
            continue;
        }
        let mut end = begin;
        while is_var_char(d.at(end)) {
            end += 1;
        }
        let name = d.slice(begin, end);
        convert_mat_mul_var(d, &name);
        pos = d.find(diff + len, var_type);
    }
}

/// `is_in_function` : la position est-elle entre des accolades ?
fn is_in_function(d: &D, diff: isize) -> bool {
    let mut pos = diff;
    let mut depth = 0;
    while depth >= 0 {
        let end = d.find(pos, b"}");
        let begin = d.find(pos, b"{");
        match (end, begin) {
            (Some(e), Some(b)) if b < e => {
                pos = b + 1;
                depth += 1;
            }
            (Some(e), Some(b)) if e < b => {
                pos = e + 1;
                depth -= 1;
            }
            (Some(e), _) => {
                pos = e + 1;
                depth -= 1;
            }
            (None, Some(b)) => {
                pos = b + 1;
                depth += 1;
            }
            (None, None) => break,
        }
    }
    depth != 0
}

/// `convert_init` : variables globales en `uniform`, une par ligne.
fn convert_init(d: &mut D, name: &[u8]) {
    let len = name.len() as isize;
    let mut pos = d.find(0, name);
    while let Some(p) = pos {
        let mut diff = p;
        if p > 0 && is_var_char(d.at(p - 1)) {
            pos = d.find(diff + len, name);
            continue;
        }
        let mut ch = p + len;
        let extra = if (b'2'..=b'9').contains(&d.at(ch)) {
            ch += 1;
            d.at(ch - 1)
        } else {
            0
        };
        if !blank(d.at(ch)) {
            pos = d.find(diff + len, name);
            continue;
        }
        let mut begin = p - 1;
        while begin > 0 && blank(d.at(begin)) {
            begin -= 1;
        }
        let qualified = |d: &D, begin: isize| d.eq_at(begin - 6, b"uniform") || d.eq_at(begin - 4, b"const");
        let b = d.at(begin);
        if b == b'(' || b == b',' || (is_var_char(b) && !qualified(d, begin)) {
            pos = d.find(diff + len, name);
            continue;
        }
        if !is_in_function(d, diff) {
            loop {
                while d.at(ch) != 0 && blank(d.at(ch)) {
                    ch += 1;
                }
                while is_var_char(d.at(ch)) {
                    ch += 1;
                }
                while d.at(ch) != 0 && blank(d.at(ch)) {
                    ch += 1;
                }
                if d.at(ch) != b',' {
                    break;
                }
                d.put(ch, b';');
                diff = ch;
                d.insert(diff + 1, b" ");
                if extra != 0 {
                    d.insert(diff + 1, &[extra]);
                }
                d.insert(diff + 1, name);
                if d.eq_at(begin - 4, b"const") {
                    d.insert(diff + 1, b"\nconst ");
                    diff += 9;
                } else {
                    d.insert(diff + 1, b"\nuniform ");
                    diff += 11;
                }
                if extra != 0 {
                    diff += 1;
                }
                ch = diff + len;
            }
            if ((d.at(ch) == b'=' && d.at(ch + 1) != b'=') || d.at(ch) == b';') && !qualified(d, begin) {
                d.insert(begin + 1, b"uniform ");
                diff += 8;
            }
        }
        pos = d.find(diff + len, name);
    }
}

/// Fonctions d'un nombre (`length(`…) : l'argument peut être un vecteur.
const SCALAR_FUNCTIONS: [&[u8]; 15] = [
    b"length(",
    b"float(",
    b"uint(",
    b"int(",
    b"asfloat(",
    b"asdouble(",
    b"asint(",
    b"asuint(",
    b"determinant(",
    b"distance(",
    b"dot(",
    b"countbits(",
    b"firstbithigh(",
    b"firstbitlow(",
    b"reversebits(",
];

/// Fonctions qui gardent la forme de leur argument.
const KEEP_FUNCTIONS: [&[u8]; 51] = [
    b"abs(",
    b"acos(",
    b"asin(",
    b"atan(",
    b"atan2(",
    b"ceil(",
    b"clamp(",
    b"cos(",
    b"cosh(",
    b"ddx(",
    b"ddy(",
    b"degrees(",
    b"exp(",
    b"exp2(",
    b"floor(",
    b"fma(",
    b"fmod(",
    b"frac(",
    b"frexp(",
    b"fwidth(",
    b"ldexp(",
    b"lerp(",
    b"log(",
    b"log10(",
    b"log2(",
    b"mad(",
    b"max(",
    b"min(",
    b"modf(",
    b"mod(",
    b"mul(",
    b"normalize(",
    b"pow(",
    b"radians(",
    b"rcp(",
    b"reflect(",
    b"refract(",
    b"round(",
    b"rsqrt(",
    b"saturate(",
    b"sign(",
    b"sin(",
    b"sincos(",
    b"sinh(",
    b"smoothstep(",
    b"sqrt(",
    b"step(",
    b"tan(",
    b"tanh(",
    b"transpose(",
    b"trunc(",
];

/// Une déclaration `float x`, `int x` (ou `float f(`…) existe-t-elle ?
fn declared(d: &D, find: &[u8], call: bool) -> bool {
    let mut t = d.find(0, find);
    while let Some(x) = t {
        let x = x + find.len() as isize;
        if call || !is_var_char(d.at(x)) {
            return true;
        }
        t = d.find(x, find);
    }
    false
}

/// `convert_vector_init` : `float3(x)` d'un seul nombre en `float3(x,x,x)`,
/// vecteurs globaux en `uniform` (initialisés par `{…}`).
fn convert_vector_init(d: &mut D, name: &[u8], count: usize) {
    let len = name.len() as isize;
    let mut pos = d.find(0, name);
    while let Some(p) = pos {
        let mut diff = p;
        let mut ch = p + len;
        let mut depth: i32 = 0;
        let mut function_depth: i32 = -1;
        let mut only_one = true;
        let mut only_numbers = true;
        let mut only_float = true;
        while d.at(ch) != 0 && (only_numbers || only_float) {
            let c = d.at(ch);
            if c == b'(' {
                depth += 1;
            } else if c == b')' {
                if depth == 0 {
                    break;
                }
                depth -= 1;
                if depth == function_depth {
                    function_depth = -1;
                }
            } else if c == b',' {
                if depth == 0 {
                    only_one = false;
                }
            } else if c == b';' {
                only_one = false;
                break;
            } else if is_var_char(c) && !c.is_ascii_digit() {
                only_numbers = false;
                let begin = ch;
                while is_var_char(d.at(ch)) {
                    ch += 1;
                }
                let starts = |list: &[&[u8]]| list.iter().any(|f| d.eq_at(begin, f));
                if d.at(ch) == b'.' {
                    let mut n = 1;
                    while is_var_char(d.at(ch + n)) {
                        n += 1;
                    }
                    if n != 2 && function_depth < 0 {
                        only_float = false;
                    }
                    ch += n - 1;
                } else if function_depth >= 0 {
                    ch -= 1;
                } else if d.at(ch) == b'(' && starts(&SCALAR_FUNCTIONS) {
                    function_depth = depth;
                    depth += 1;
                } else if d.at(ch) == b'(' && starts(&KEEP_FUNCTIONS) {
                    depth += 1;
                } else {
                    let call = d.at(ch) == b'(';
                    let ident = d.slice(begin, ch + isize::from(call));
                    let mut found = declared(d, &[b"float ".as_slice(), &ident].concat(), call)
                        || declared(d, &[b"int ".as_slice(), &ident].concat(), call);
                    if !found && !call {
                        let find = [b"#define ".as_slice(), &d.slice(begin, ch)].concat();
                        let mut t = d.find(0, &find);
                        while let Some(x) = t {
                            let mut x = x + find.len() as isize;
                            if !is_var_char(d.at(x)) {
                                while blank(d.at(x)) {
                                    x += 1;
                                }
                                if d.at(x).is_ascii_digit() {
                                    found = true;
                                    break;
                                }
                            }
                            t = d.find(x, &find);
                        }
                    }
                    if !found {
                        only_float = false;
                    } else if call {
                        function_depth = depth;
                    }
                    ch -= 1;
                }
            } else if !c.is_ascii_digit() && !matches!(c, b'.' | b' ' | b'\t' | b'+' | b'-' | b'*' | b'/') {
                only_numbers = false;
            }
            ch += 1;
        }
        let mut end_diff = ch;
        if count > 1 && only_one && (only_numbers || only_float) {
            // Un seul argument simple : répété pour chaque composante.
            let found_len = ch - p + 1;
            let found = d.slice(p, ch + 1);
            let arg = d.slice(p + len, ch);
            let mut replacement = name.to_vec();
            replacement.extend_from_slice(&arg);
            for _ in 1..count {
                replacement.push(b',');
                replacement.extend_from_slice(&arg);
            }
            replacement.push(b')');
            d.replace(&found, &replacement);
            end_diff = end_diff - found_len + replacement.len() as isize;
        }
        if !is_in_function(d, diff) {
            let mut begin = diff - 1;
            while begin > 0 && blank(d.at(begin)) {
                begin -= 1;
            }
            if d.at(begin) == b'=' {
                begin -= 1;
                while begin > 0 && blank(d.at(begin)) {
                    begin -= 1;
                }
                while is_var_char(d.at(begin)) {
                    begin -= 1;
                }
                while begin > 0 && blank(d.at(begin)) {
                    begin -= 1;
                }
                if d.eq_at(begin - len + 2, &name[..name.len() - 1]) {
                    begin -= len - 1;
                    while begin > 0 && blank(d.at(begin)) {
                        begin -= 1;
                    }
                    if !d.eq_at(begin - 6, b"uniform") && !d.eq_at(begin - 4, b"const") {
                        d.insert(begin + 1, b"uniform ");
                        diff += 8;
                        end_diff += 8;
                    }
                    if d.at(end_diff) == b')' {
                        if count > 1 {
                            d.put(end_diff, b'}');
                            d.remove(diff, len);
                            d.insert(diff, b"{");
                        } else {
                            d.remove(end_diff, 1);
                            d.remove(diff, len);
                        }
                    }
                }
            }
        }
        pos = d.find(diff + len, name);
    }
}

/// `convert_if0` : blocs `#if 0` retirés.
fn convert_if0(d: &mut D) {
    let mut begin = d.find(0, b"#if 0");
    while let Some(b) = begin {
        let diff = b;
        let Some(end) = d.find(b, b"#endif") else { return };
        let el = d.find(b, b"#else");
        let eli = d.find(b, b"#elif");
        if let Some(i) = eli
            && i < end
            && el.is_none_or(|e| i < e)
        {
            // `#elif` en `#if` (le C compte jusqu'au `#else` qui suit).
            d.remove(diff, el.unwrap_or(i) - b + 5);
            d.insert(diff, b"#if");
            begin = d.find(diff + 3, b"#if 0");
        } else if let Some(e) = el
            && e < end
        {
            d.remove(end, 6);
            d.remove(diff, e - b + 5);
            begin = d.find(diff, b"#if 0");
        } else {
            d.remove(diff, end - b + 6);
            begin = d.find(diff, b"#if 0");
        }
    }
}

/// `convert_if1` : seul le contenu des blocs `#if 1` reste.
fn convert_if1(d: &mut D) {
    let mut begin = d.find(0, b"#if 1");
    while let Some(b) = begin {
        let diff = b;
        let Some(end) = d.find(b, b"#endif") else { return };
        let el = d.find(b, b"#el");
        match el {
            Some(e) if e < end => d.remove(e, end - e + 6),
            _ => d.remove(end, 6),
        }
        if let Some(nl) = d.find(diff, b"\n") {
            d.remove(diff, nl - diff);
        }
        begin = d.find(diff, b"#if 1");
    }
}

/// `convert_return` : la couleur de sortie devient la valeur rendue.
fn convert_return(d: &mut D, var: &[u8], main_diff: isize) {
    let vlen = var.len() as isize;
    if var.is_empty() {
        return;
    }
    let commented = |d: &D, p: isize| {
        let mut b = p - 1;
        while d.at(b) != b'\n' && !(d.at(b) == b'/' && d.at(b + 1) == b'/') && b > 0 {
            b -= 1;
        }
        d.at(b) == b'/' && d.at(b + 1) == b'/'
    };
    let assign =
        |d: &D, ch: isize| d.at(ch) == b'=' || (d.at(ch + 1) == b'=' && matches!(d.at(ch), b'*' | b'/' | b'+' | b'-'));
    let mut count = 0;
    let mut pos = d.find(main_diff, var);
    while let Some(p) = pos {
        if is_var_char(d.at(p - 1)) || (d.at(p - 1) == b'/' && d.at(p - 2) == b'/') {
            pos = d.find(p + vlen, var);
            continue;
        }
        let mut ch = p + vlen;
        if d.at(ch) == b'.' {
            ch += 1;
            while is_var_char(d.at(ch)) {
                ch += 1;
            }
        }
        while blank(d.at(ch)) {
            ch += 1;
        }
        if assign(d, ch) && !commented(d, p) {
            count += 1;
        }
        pos = d.find(p + vlen, var);
    }
    if count == 0 {
        return;
    }
    if count == 1 {
        let mut pos = d.find(main_diff, var);
        while let Some(p) = pos {
            if is_var_char(d.at(p - 1)) || commented(d, p) {
                pos = d.find(p + vlen, var);
                continue;
            }
            let mut diff = p;
            let mut ch = p + vlen;
            let mut contains_alpha = true;
            if d.at(ch) == b'.' {
                contains_alpha = false;
                ch += 1;
                while is_var_char(d.at(ch)) {
                    if matches!(d.at(ch), b'a' | b'A' | b'w' | b'W') {
                        contains_alpha = true;
                    }
                    ch += 1;
                }
            }
            while blank(d.at(ch)) {
                ch += 1;
            }
            let removed = if d.at(ch) == b'=' {
                Some(ch - p + 1)
            } else if d.at(ch + 1) == b'=' && matches!(d.at(ch), b'*' | b'/' | b'+' | b'-') {
                Some(ch - p + 2)
            } else {
                None
            };
            if let Some(n) = removed {
                d.remove(diff, n);
                if contains_alpha {
                    d.insert(diff, b"return ");
                } else {
                    d.insert(diff, b"return float4(");
                    while diff < d.len() && d.at(diff) != b';' {
                        diff += 1;
                    }
                    d.insert(diff, b",1.0)");
                }
                return;
            }
            pos = d.find(diff + vlen, var);
        }
        return;
    }
    let mut replaced = 0;
    let mut start_diff = 0;
    let mut declared = false;
    if let Some(b) = d.find(main_diff, b"{") {
        let insert_diff = b + 1;
        d.insert(insert_diff, b" = float4(0.0,0.0,0.0,1.0);\n");
        d.insert(insert_diff, var);
        d.insert(insert_diff, b"\n\tfloat4 ");
        declared = true;
        start_diff = insert_diff - main_diff + 37 + vlen;
    }
    let mut pos = d.find(main_diff + start_diff, var);
    while let Some(p) = pos {
        let mut diff = p;
        let mut ch = p + vlen;
        let mut part = false;
        if d.at(ch) == b'.' {
            part = true;
            ch += 1;
            while is_var_char(d.at(ch)) {
                ch += 1;
            }
        }
        while blank(d.at(ch)) {
            ch += 1;
        }
        let compound = d.at(ch + 1) == b'=' && matches!(d.at(ch), b'*' | b'/' | b'+' | b'-');
        if d.at(ch) == b'=' || compound {
            replaced += 1;
            if replaced == 1 && !declared {
                if part || compound {
                    d.insert(diff, b" = float4(0.0,0.0,0.0,1.0);\n");
                    d.insert(diff, var);
                    d.insert(diff, b"float4 ");
                    diff += 35 + vlen;
                } else {
                    d.insert(diff, b"float4 ");
                    diff += 7;
                }
            } else if replaced == count {
                if part || compound {
                    while d.at(ch) != b';' && d.at(ch) != 0 {
                        ch += 1;
                    }
                    diff = ch + 1;
                    d.insert(diff, b";");
                    d.insert(diff, var);
                    d.insert(diff, b"\n\treturn ");
                } else {
                    d.remove(diff, ch - p + 1);
                    d.insert(diff, b"return ");
                }
                return;
            }
        }
        pos = d.find(diff + vlen, var);
    }
}

/// `shader_filter_convert` : texte converti, `None` si le texte n'a pas de
/// fonction principale reconnue (le bouton ne fait alors rien).
pub fn convert(text: &str) -> Option<String> {
    let mut d = D { a: text.as_bytes().to_vec() };
    let mut start_diff: isize = 24;
    let mut main_no_args = false;
    let mut uv = 0;
    let mut main_pos = d.find(0, b"void mainImage(out vec4");
    if main_pos.is_none() {
        main_pos = d.find(0, b"void mainImage( out vec4");
        start_diff += 1;
    }
    if main_pos.is_none() {
        main_pos = d.find(0, b"void main()");
        if main_pos.is_some() {
            main_no_args = true;
        }
    }
    if main_pos.is_none() {
        main_pos = d.find(0, b"vec4 effect(vec4");
        start_diff = 17;
        uv = 1;
    }
    let main_diff = main_pos?;
    let return_color_name;
    let coord_name: Vec<u8>;
    if main_no_args {
        d.replace(b"void main()", b"float4 mainImage(VertData v_in) : TARGET");
        if d.find(0, b"varying vec2 position;").is_some() {
            uv = 1;
            coord_name = b"position".to_vec();
        } else if d.find(0, b"varying vec2 pos;").is_some() {
            uv = 1;
            coord_name = b"pos".to_vec();
        } else if d.find(0, b"fNormal").is_some() {
            uv = 2;
            coord_name = b"fNormal".to_vec();
        } else {
            uv = 0;
            coord_name = b"gl_FragCoord".to_vec();
        }
        if let Some(out_start) = d.find(0, b"out vec4") {
            let mut start = out_start + 9;
            while blank(d.at(start)) {
                start += 1;
            }
            let mut end = start;
            while !matches!(d.at(end), b' ' | b'\t' | b'\n' | b',' | b'(' | b')' | b';' | 0) {
                end += 1;
            }
            return_color_name = d.slice(start, end);
            while blank(d.at(end)) {
                end += 1;
            }
            if d.at(end) == b';' {
                d.remove(out_start, end + 1 - out_start);
            }
        } else {
            return_color_name = b"gl_FragColor".to_vec();
        }
    } else {
        let mut start = main_diff + start_diff;
        while blank(d.at(start)) {
            start += 1;
        }
        let mut end = start;
        while !matches!(d.at(end), b' ' | b'\t' | b'\n' | b',' | b')' | 0) {
            end += 1;
        }
        return_color_name = d.slice(start, end);
        let mut start = d.find(end, b",")? + 1;
        while blank(d.at(start)) {
            start += 1;
        }
        let v2i = d.find(start, b"in vec2 ");
        let v2 = d.find(start, b"vec2 ");
        let close = d.find(start, b")");
        if let (Some(a), Some(c)) = (v2i, close)
            && a < c
        {
            start = a + 8;
        } else if let (Some(a), Some(c)) = (v2, close)
            && a < c
        {
            start = a + 5;
        } else {
            if d.at(start) == b'i' && d.at(start + 1) == b'n' && blank(d.at(start + 2)) {
                start += 3;
            }
            while blank(d.at(start)) {
                start += 1;
            }
            if d.eq_at(start, b"vec2") && blank(d.at(start + 4)) {
                start += 5;
            }
        }
        while blank(d.at(start)) {
            start += 1;
        }
        let mut end = start;
        while !matches!(d.at(end), b' ' | b'\t' | b'\n' | b',' | b')' | 0) {
            end += 1;
        }
        coord_name = d.slice(start, end);
        while d.at(end) != b')' && d.at(end) != 0 {
            end += 1;
        }
        d.remove(main_diff, end - main_diff + 1);
        d.insert(main_diff, b"float4 mainImage(VertData v_in) : TARGET");
    }

    convert_return(&mut d, &return_color_name, main_diff);

    if coord_name != b"fragCoord" && !coord_name.is_empty() {
        if coord_name.windows(9).any(|w| w == b"fragCoord") {
            d.replace(&coord_name, b"fragCoord");
        } else {
            let clen = coord_name.len() as isize;
            let mut pos = d.find(0, &coord_name);
            while let Some(p) = pos {
                let diff = p;
                if (main_no_args || diff < main_diff || diff > main_diff + 24)
                    && !is_var_char(d.at(p - 1))
                    && !is_var_char(d.at(p + clen))
                {
                    d.remove(diff, clen);
                    d.insert(diff, b"fragCoord");
                    pos = d.find(diff + 9, &coord_name);
                } else {
                    pos = d.find(diff + clen, &coord_name);
                }
            }
        }
    }

    convert_if0(&mut d);
    convert_if1(&mut d);

    let r = |d: &mut D, a: &str, b: &str| d.replace(a.as_bytes(), b.as_bytes());
    r(&mut d, "varying vec3", "//varying vec3");
    r(&mut d, "precision highp float;", "//precision highp float;");
    if uv == 1 {
        r(&mut d, "fragCoord", "v_in.uv");
    } else if uv == 2 {
        r(&mut d, "fragCoord.xy", "v_in.uv");
        r(&mut d, "fragCoord", "float3(v_in.uv,0.0)");
    } else {
        r(&mut d, "fragCoord.xy/iResolution.xy", "v_in.uv");
        r(&mut d, "fragCoord.xy / iResolution.xy", "v_in.uv");
        r(&mut d, "fragCoord/iResolution.xy", "v_in.uv");
        r(&mut d, "fragCoord / iResolution.xy", "v_in.uv");
        r(&mut d, "fragCoord", "(v_in.uv * uv_size)");
        r(&mut d, "gl_FragCoord.xy/iResolution.xy", "v_in.uv");
        r(&mut d, "gl_FragCoord.xy / iResolution.xy", "v_in.uv");
        r(&mut d, "gl_FragCoord/iResolution.xy", "v_in.uv");
        r(&mut d, "gl_FragCoord / iResolution.xy", "v_in.uv");
        r(&mut d, "gl_FragCoord", "(v_in.uv * uv_size)");
    }
    r(&mut d, "love_ScreenSize", "uv_size");
    r(&mut d, "u_resolution", "uv_size");
    r(&mut d, "uResolution", "uv_size");
    r(&mut d, "iResolution.xyz", "float3(uv_size,0.0)");
    r(&mut d, "iResolution.xy", "uv_size");
    r(&mut d, "iResolution.x", "uv_size.x");
    r(&mut d, "iResolution.y", "uv_size.y");
    r(&mut d, "iResolution", "float4(uv_size,uv_pixel_interval)");
    r(&mut d, "uniform vec2 uv_size;", "");
    if d.find(0, b"iTime").is_some() {
        r(&mut d, "iTime", "elapsed_time");
    } else if d.find(0, b"uTime").is_some() {
        r(&mut d, "uTime", "elapsed_time");
    } else if d.find(0, b"u_time").is_some() {
        r(&mut d, "u_time", "elapsed_time");
    } else {
        r(&mut d, "time", "elapsed_time");
    }
    r(&mut d, "uniform float elapsed_time;", "");
    r(&mut d, "iDate.w", "local_time");
    for (a, b) in [
        ("bvec2", "bool2"),
        ("bvec3", "bool3"),
        ("bvec4", "bool4"),
        ("ivec4", "int4"),
        ("ivec3", "int3"),
        ("ivec2", "int2"),
        ("uvec4", "uint4"),
        ("uvec3", "uint3"),
        ("uvec2", "uint2"),
        ("vec4", "float4"),
        ("vec3", "float3"),
        ("vec2", "float2"),
        (" number ", " float "),
        ("dFdx(", "ddx("),
        ("dFdy(", "ddy("),
        ("mix(", "lerp("),
        ("fract(", "frac("),
        ("inversesqrt(", "rsqrt("),
        ("extern bool", "uniform bool"),
        ("extern uint", "uniform uint"),
        ("extern int", "uniform int"),
        ("extern float", "uniform float"),
    ] {
        r(&mut d, a, b);
    }
    for n in ["bool", "uint", "int", "float"] {
        convert_init(&mut d, n.as_bytes());
    }
    for (n, c) in [
        ("bool(", 1),
        ("bool2(", 2),
        ("bool3(", 3),
        ("bool4(", 4),
        ("uint(", 1),
        ("uint2(", 2),
        ("uint3(", 3),
        ("uint4(", 4),
        ("int(", 1),
        ("int2(", 2),
        ("int3(", 3),
        ("int4(", 4),
        ("float(", 1),
        ("float2(", 2),
        ("float3(", 3),
        ("float4(", 4),
        ("mat2(", 4),
        ("mat3(", 9),
        ("mat4(", 16),
    ] {
        convert_vector_init(&mut d, n.as_bytes(), c);
    }
    convert_atan(&mut d);
    for m in ["mat2", "mat3", "mat4"] {
        convert_mat_mul(&mut d, m.as_bytes());
    }
    r(&mut d, "point(", "point2(");
    r(&mut d, "line(", "line2(");
    r(&mut d, "#version ", "//#version ");
    convert_if_defined(&mut d);
    r(&mut d, "acos(-1.0)", "3.14159265359");
    r(&mut d, "acos(-1.)", "3.14159265359");
    r(&mut d, "acos(-1)", "3.14159265359");

    let has = |d: &D, s: &str| d.find(0, s.as_bytes()).is_some();
    let mut insert_text = String::from("#ifndef OPENGL\n");
    for (m, def) in [("mat2", "float2x2"), ("mat3", "float3x3"), ("mat4", "float4x4")] {
        if has(&d, m) {
            insert_text.push_str(&format!("#define {m} {def}\n"));
        }
    }
    if has(&d, "mod(") {
        insert_text.push_str("#define mod(x,y) ((x) - (y) * floor((x) / (y)))\n");
    }
    if has(&d, "lessThan(") {
        insert_text.push_str("#define lessThan(a,b) ((a) < (b))\n");
    }
    if has(&d, "greaterThan(") {
        insert_text.push_str("#define greaterThan(a,b) ((a) > (b))\n");
    }
    insert_text.push_str("#endif\n");
    if has(&d, "iMouse") && !has(&d, "float2 iMouse") {
        insert_text.push_str(
            "uniform float4 iMouse<\nstring widget_type = \"slider\";\nfloat minimum=0.0;\nfloat maximum=1000.0;\nfloat step=1.0;\n>;\n",
        );
    }
    if has(&d, "iFrame") && !has(&d, "float iFrame") {
        insert_text.push_str("uniform float iFrame;\n");
    }
    if has(&d, "iSampleRate") && !has(&d, "float iSampleRate") {
        insert_text.push_str("uniform float iSampleRate;\n");
    }
    if has(&d, "iTimeDelta") && !has(&d, "float iTimeDelta") {
        insert_text.push_str("uniform float iTimeDelta;\n");
    }

    // Lectures de textures : la première est l'image du filtre, les
    // suivantes des paramètres texture.
    const TEXTURE_FIND: [&[u8]; 5] = [b"texture(", b"texture2D(", b"texelFetch(", b"Texel(", b"textureLod("];
    let first = |d: &D, from: isize, n: usize| {
        let mut best: Option<(isize, isize)> = None;
        for f in &TEXTURE_FIND[..n] {
            if let Some(t) = d.find(from, f)
                && best.is_none_or(|(b, _)| t < b)
            {
                best = Some((t, f.len() as isize));
            }
        }
        best
    };
    let mut num_textures = 0;
    let mut texture = first(&d, 0, 5);
    while let Some((t, texture_diff)) = texture {
        let diff = t;
        if is_var_char(d.at(t - 1)) {
            texture = first(&d, diff + texture_diff, 3);
            continue;
        }
        let mut start = t + texture_diff;
        while blank(d.at(start)) {
            start += 1;
        }
        let mut end = start;
        while !matches!(d.at(end), b' ' | b'\t' | b',' | b')' | b'\n' | 0) {
            end += 1;
        }
        let texture_name = d.slice(start, end);
        let replacing = d.slice(t, end);
        let mut replacement = Vec::new();
        if num_textures > 0 {
            replacement.extend_from_slice(&texture_name);
            replacement.extend_from_slice(b".Sample(textureSampler");
            insert_text.push_str("uniform texture2d ");
            insert_text.push_str(&String::from_utf8_lossy(&texture_name));
            insert_text.push_str(";\n");
        } else {
            replacement.extend_from_slice(b"image.Sample(textureSampler");
        }
        d.replace(&replacing, &replacement);
        let mut size_of = b"textureSize(".to_vec();
        size_of.extend_from_slice(&texture_name);
        size_of.extend_from_slice(b", 0)");
        d.replace(&size_of, b"uv_size");
        let n = size_of.len();
        size_of.splice(n - 4.., b",0)".iter().copied());
        d.replace(&size_of, b"uv_size");
        num_textures += 1;
        texture = first(&d, diff + texture_diff, 5);
    }
    if insert_text.len() > 24 {
        d.insert(0, insert_text.as_bytes());
    }
    Some(String::from_utf8_lossy(&d.a).into_owned())
}

/// Nom du bouton « Convert Shader ».
pub const BUTTON: &str = "shader_convert";

/// Clic sur « Convert Shader » : le texte converti remplace celui des
/// réglages (rien si le texte n'a pas de fonction principale reconnue).
pub fn apply(s: &mut obs_data::Data) {
    if let Some(t) = convert(s.get_string("shader_text")) {
        s.set_string("shader_text", &t);
    }
}

/// `shader_filter_text_changed` : le texte a-t-il une fonction principale
/// que « Convert Shader » sait réécrire ?
pub fn can_convert(text: &str) -> bool {
    ["void mainImage( out vec4", "void mainImage(out vec4", "void main()", "vec4 effect(vec4"]
        .iter()
        .any(|p| text.contains(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Le shader par défaut d'un nouveau Shadertoy, converti puis compilé
    /// par le moteur d'effets comme le texte d'un filtre.
    #[test]
    fn shadertoy_par_defaut() {
        let glsl = "void mainImage( out vec4 fragColor, in vec2 fragCoord )\n{\n    // Normalized pixel coordinates (from 0 to 1)\n    vec2 uv = fragCoord/iResolution.xy;\n\n    // Time varying pixel color\n    vec3 col = 0.5 + 0.5*cos(iTime+uv.xyx+vec3(0,2,4));\n\n    // Output to screen\n    fragColor = vec4(col,1.0);\n}\n";
        assert!(can_convert(glsl));
        let hlsl = convert(glsl).unwrap();
        assert_eq!(
            hlsl,
            "float4 mainImage(VertData v_in) : TARGET\n{\n    // Normalized pixel coordinates (from 0 to 1)\n    float2 uv = v_in.uv;\n\n    // Time varying pixel color\n    float3 col = 0.5 + 0.5*cos(elapsed_time+uv.xyx+float3(0,2,4));\n\n    // Output to screen\n    return  float4(col,1.0);\n}\n"
        );
        let mut s = obs_data::Data::new();
        s.set_string("shader_text", &hlsl);
        let l = crate::shader_filter::load(&s);
        assert!(matches!(l, crate::shader_filter::Loaded::Ok(_)), "{l:?}");
    }

    /// Parité avec le C : `tests/data/shader_convert/*.hlsl` est la sortie
    /// de `shader_filter_convert` du plugin, compilé à part avec `dstr.c` de
    /// libobs, pour chaque `*.glsl` (Shadertoy, GLSL Sandbox, LÖVE,
    /// matrices, textures, `#if`, variables globales…).
    #[test]
    fn parite_avec_le_c() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/shader_convert");
        let read = |p: &std::path::Path| std::fs::read_to_string(p).unwrap().replace("\r\n", "\n");
        let mut n = 0;
        let mut diffs = Vec::new();
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_none_or(|x| x != "glsl") {
                continue;
            }
            n += 1;
            let got = convert(&read(&p)).unwrap_or_default();
            let want = read(&p.with_extension("hlsl"));
            if got != want {
                diffs.push(format!("{}\n--- C ---\n{want}\n--- Rust ---\n{got}", p.display()));
            }
        }
        assert!(n >= 14, "{n} cas");
        assert!(diffs.is_empty(), "{}", diffs.join("\n\n"));
    }

    /// Le bouton des réglages : visible pour un texte GLSL, il le réécrit,
    /// puis disparaît (le texte n'a plus de fonction GLSL).
    #[test]
    fn bouton_des_reglages() {
        let mut s = obs_data::Data::new();
        s.set_string("shader_text", "void mainImage(out vec4 c, in vec2 f)\n{\n    c = vec4(1.0);\n}\n");
        let visible = |s: &obs_data::Data| {
            let mut p = obs_properties::Properties::new();
            crate::shader_filter::properties(&mut p, s, &[]);
            p.get(BUTTON).expect("bouton « Convert Shader »").visible()
        };
        assert!(visible(&s));
        crate::props::apply(&mut s, BUTTON, crate::props::Edit::Click);
        assert!(s.get_string("shader_text").starts_with("float4 mainImage(VertData v_in) : TARGET"));
        assert!(!visible(&s));
        assert!(matches!(crate::shader_filter::load(&s), crate::shader_filter::Loaded::Ok(_)));
    }

    #[test]
    fn sans_fonction_principale() {
        assert!(!can_convert("float4 mainImage(VertData v_in) : TARGET { return 0; }"));
        assert_eq!(convert("float x;"), None);
    }

    /// `atan(y, x)` en `atan2`, `mod` défini pour HLSL, variable globale en
    /// `uniform`, `vec3(1.0)` répété.
    #[test]
    fn remplacements() {
        let glsl = "float speed = 2.0;\nvoid mainImage(out vec4 c, in vec2 p)\n{\n    float a = atan(p.y, p.x);\n    vec3 v = vec3(1.0);\n    c = vec4(v * mod(a, speed), 1.0);\n}\n";
        let hlsl = convert(glsl).unwrap();
        assert!(
            hlsl.starts_with("#ifndef OPENGL\n#define mod(x,y) ((x) - (y) * floor((x) / (y)))\n#endif\n"),
            "{hlsl}"
        );
        assert!(hlsl.contains("uniform float speed = 2.0;"), "{hlsl}");
        assert!(hlsl.contains("atan2((v_in.uv * uv_size).y, (v_in.uv * uv_size).x)"), "{hlsl}");
        assert!(hlsl.contains("float3 v = float3(1.0,1.0,1.0);"), "{hlsl}");
        assert!(hlsl.contains("return  float4(v * mod(a, speed), 1.0);"), "{hlsl}");
    }
}
