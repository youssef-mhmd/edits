//! Content streams split into operators: each with its operands and the
//! bytes it came from, so an edit can rewrite one operator and keep the rest
//! of the stream as it was. Junk is skipped, never fatal.

use crate::pdf::object::{self, Dict, Obj, is_white, skip_ws};

/// One operator and its operands.
#[derive(Debug, Clone, PartialEq)]
pub struct Op {
    /// The operator, such as `Tj` or `re`.
    pub name: Vec<u8>,
    pub args: Vec<Obj>,
    /// Bytes of the stream from the first operand to the end of the operator.
    pub span: (usize, usize),
    /// Inline images (`BI`): the bytes of the image data.
    pub data: Option<(usize, usize)>,
}

impl Op {
    pub fn is(&self, name: &[u8]) -> bool {
        self.name == name
    }

    /// Operand `i` as a number.
    pub fn num(&self, i: usize) -> Option<f64> {
        match self.args.get(i)? {
            Obj::Int(n) => Some(*n as f64),
            Obj::Real(r) => Some(*r),
            _ => None,
        }
    }

    /// The last `n` operands as numbers (operators take theirs from the end).
    pub fn nums(&self, n: usize) -> Option<Vec<f64>> {
        let start = self.args.len().checked_sub(n)?;
        (start..self.args.len()).map(|i| self.num(i)).collect()
    }
}

/// Operands kept before an operator; more means junk (hostile files).
const MAX_ARGS: usize = 4096;

/// The operators of a content stream.
pub fn ops(b: &[u8]) -> Vec<Op> {
    let mut out = Vec::new();
    let mut args = Vec::new();
    let mut start = None;
    let mut p = 0;
    loop {
        skip_ws(b, &mut p);
        let Some(&c) = b.get(p) else { break };
        let at = p;
        let obj = match c {
            b'/' | b'(' | b'<' | b'[' | b'0'..=b'9' | b'+' | b'-' | b'.' => match object::parse(b, &mut p) {
                Ok(o) => Some(o),
                Err(_) => {
                    // Unparsable operand: drop it and go on after it.
                    p = at + 1;
                    args.clear();
                    start = None;
                    continue;
                }
            },
            _ => None,
        };
        if let Some(o) = obj {
            if args.len() < MAX_ARGS {
                start.get_or_insert(at);
                args.push(o);
            }
            continue;
        }
        let word = object::token(b, &mut p).to_vec();
        if word.is_empty() {
            // A stray delimiter such as `)` or `]`.
            p += 1;
            continue;
        }
        match word.as_slice() {
            b"true" | b"false" | b"null" => {
                start.get_or_insert(at);
                args.push(match word.as_slice() {
                    b"true" => Obj::Bool(true),
                    b"false" => Obj::Bool(false),
                    _ => Obj::Null,
                });
                continue;
            }
            b"BI" => {
                let s = start.take().unwrap_or(at);
                args.clear();
                let (dict, data, end) = inline_image(b, p);
                p = end;
                out.push(Op { name: word, args: vec![Obj::Dict(dict)], span: (s, end), data });
                continue;
            }
            _ => {}
        }
        let s = start.take().unwrap_or(at);
        out.push(Op { name: word, args: std::mem::take(&mut args), span: (s, p), data: None });
    }
    out
}

/// An inline image after `BI` at `p`: its dictionary, its data and where `EI` ends.
fn inline_image(b: &[u8], mut p: usize) -> (Dict, Option<(usize, usize)>, usize) {
    let mut d = Dict::default();
    loop {
        skip_ws(b, &mut p);
        match b.get(p) {
            None => return (d, None, p),
            Some(b'/') => {
                let mut q = p;
                let Ok(Obj::Name(k)) = object::parse(b, &mut q) else { return (d, None, q.max(p + 1)) };
                p = q;
                match object::parse(b, &mut p) {
                    Ok(v) => d.set(&k, v),
                    Err(_) => return (d, None, p),
                }
            }
            Some(_) => {
                let w = object::token(b, &mut p);
                if w == b"ID" {
                    break;
                }
                if w.is_empty() {
                    p += 1;
                }
            }
        }
    }
    // One white-space byte after ID, then the data up to an EI that stands
    // alone. The data can hold "EI" by chance, so the EI must be followed
    // by white space or the end, and preceded by white space.
    let data_start = (p + 1).min(b.len());
    let mut q = data_start;
    while q + 1 < b.len() {
        if b[q] == b'E'
            && b[q + 1] == b'I'
            && (q == data_start || is_white(b[q - 1]))
            && b.get(q + 2).is_none_or(|&c| is_white(c))
        {
            let mut end_data = q;
            if end_data > data_start && is_white(b[end_data - 1]) {
                end_data -= 1;
            }
            return (d, Some((data_start, end_data)), q + 2);
        }
        q += 1;
    }
    (d, Some((data_start, b.len())), b.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(b: &[u8]) -> Vec<String> {
        ops(b).iter().map(|o| String::from_utf8_lossy(&o.name).into_owned()).collect()
    }

    #[test]
    fn operators_with_operands_and_spans() {
        let src = b"q 1 0 0 1 72 700 cm BT /F1 12 Tf (Hello) Tj [(W) -120 (orld)] TJ ET Q";
        let o = ops(src);
        assert_eq!(names(src), ["q", "cm", "BT", "Tf", "Tj", "TJ", "ET", "Q"]);
        assert_eq!(o[1].nums(6).unwrap(), vec![1.0, 0.0, 0.0, 1.0, 72.0, 700.0]);
        let tj = &o[4];
        assert_eq!(&src[tj.span.0..tj.span.1], b"(Hello) Tj");
        assert_eq!(tj.args, vec![Obj::Str(b"Hello".to_vec())]);
    }

    #[test]
    fn inline_images_and_their_data() {
        let src = b"q BI /W 2 /H 1 /BPC 8 /CS /G ID \x00EI\xff EI Q";
        let o = ops(src);
        assert_eq!(names(src), ["q", "BI", "Q"]);
        let (s, e) = o[1].data.unwrap();
        assert_eq!(&src[s..e], b"\x00EI\xff", "an EI inside the data is not the end");
        assert_eq!(o[1].args[0].as_dict().and_then(|d| d.get(b"W")).and_then(Obj::as_int), Some(2));
    }

    #[test]
    fn junk_is_skipped() {
        let src = b") ] 1 2 } m %comment\n 3 4 l S";
        assert_eq!(names(src), ["m", "l", "S"]);
        assert!(ops(b"").is_empty());
        assert_eq!(names(b"BI /W 1 ID"), ["BI"]);
    }
}
