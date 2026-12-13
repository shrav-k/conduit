//! Fractional keys in ASCII order. The first byte encodes the integer's length.

const DIGITS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

fn integer_len(head: u8) -> usize {
    if head >= b'a' {
        usize::from(head - b'a') + 1
    } else {
        usize::from(b'Z' - head) + 1
    }
}

fn digit(byte: u8) -> usize {
    DIGITS.iter().position(|&d| d == byte).unwrap()
}

fn step(integer: &str, forward: bool) -> Option<String> {
    let mut bytes = integer.as_bytes().to_vec();
    for i in (1..bytes.len()).rev() {
        let d = digit(bytes[i]);
        if forward && d < 61 || !forward && d > 0 {
            bytes[i] = DIGITS[if forward { d + 1 } else { d - 1 }];
            return Some(String::from_utf8(bytes).unwrap());
        }
        bytes[i] = if forward { b'0' } else { b'z' };
    }
    let head = bytes[0];
    let next = match (head, forward) {
        (b'z', true) | (b'A', false) => return None,
        (b'Z', true) => b'a',
        (b'a', false) => b'Z',
        (_, true) => head + 1,
        (_, false) => head - 1,
    };
    let mut bytes = vec![if forward { b'0' } else { b'z' }; integer_len(next) + 1];
    bytes[0] = next;
    Some(String::from_utf8(bytes).unwrap())
}

fn fraction(left: &[u8], right: Option<&[u8]>) -> String {
    let mut out = String::new();
    let mut a = left;
    let mut b = right;
    loop {
        let lo = a.first().copied().map_or(0, digit);
        let hi = b.and_then(|s| s.first().copied()).map_or(62, digit);
        if lo == hi {
            out.push(DIGITS[lo] as char);
            a = a.get(1..).unwrap_or_default();
            b = b.map(|s| &s[1..]);
        } else if hi - lo > 1 {
            out.push(DIGITS[(lo + hi) / 2] as char);
            return out;
        } else if b.is_some_and(|s| s.len() > 1) {
            out.push(DIGITS[hi] as char);
            return out;
        } else {
            out.push(DIGITS[lo] as char);
            a = a.get(1..).unwrap_or_default();
            b = None;
        }
    }
}

pub(crate) fn between(left: Option<&str>, right: Option<&str>) -> String {
    debug_assert!(left.zip(right).is_none_or(|(a, b)| a < b));
    let Some(a) = left else {
        let Some(b) = right else { return "a0".into() };
        let n = integer_len(b.as_bytes()[0]) + 1;
        return if b.len() > n {
            b[..n].into()
        } else {
            step(b, false).expect("order-key rule: integer range exhausted")
        };
    };
    let n = integer_len(a.as_bytes()[0]) + 1;
    let ai = &a[..n];
    if let Some(b) = right {
        let m = integer_len(b.as_bytes()[0]) + 1;
        if ai == &b[..m] {
            return format!(
                "{ai}{}",
                fraction(&a.as_bytes()[n..], Some(&b.as_bytes()[m..]))
            );
        }
    }
    if let Some(next) = step(ai, true)
        && right.is_none_or(|b| next.as_str() < b)
    {
        return next;
    }
    format!("{ai}{}", fraction(&a.as_bytes()[n..], None))
}

/// Keep a longest increasing subsequence of the surviving old keys.
pub(crate) fn assign(old: &[Option<&str>]) -> Vec<String> {
    let mut tails: Vec<usize> = Vec::new();
    let mut previous = vec![None; old.len()];
    for (i, key) in old.iter().enumerate() {
        if let Some(key) = key {
            let at = tails.partition_point(|&j| old[j].unwrap() < *key);
            previous[i] = at.checked_sub(1).map(|j| tails[j]);
            if at == tails.len() {
                tails.push(i)
            } else {
                tails[at] = i
            }
        }
    }
    let mut keep = vec![false; old.len()];
    let mut cursor = tails.last().copied();
    while let Some(i) = cursor {
        keep[i] = true;
        cursor = previous[i];
    }
    let mut out = Vec::with_capacity(old.len());
    let mut right = 0;
    for i in 0..old.len() {
        if keep[i] {
            out.push(old[i].unwrap().to_owned());
        } else {
            if right <= i {
                right = (i + 1..old.len()).find(|&j| keep[j]).unwrap_or(old.len());
            }
            out.push(between(
                out.last().map(String::as_str),
                old.get(right).copied().flatten(),
            ));
        }
    }
    out
}
