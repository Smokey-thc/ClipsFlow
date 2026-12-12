pub fn nals(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut i = 0;
    let mut start = None;
    while i + 3 <= data.len() {
        let sc = if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            3
        } else if i + 4 <= data.len() && data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 0 && data[i + 3] == 1 {
            4
        } else {
            0
        };
        if sc > 0 {
            if let Some(s) = start {
                out.push(trim_zeros(&data[s..i]));
            }
            i += sc;
            start = Some(i);
        } else {
            i += 1;
        }
    }
    if let Some(s) = start {
        out.push(&data[s..]);
    } else if !data.is_empty() {
        out.push(data);
    }
    out.into_iter().filter(|n| !n.is_empty()).collect()
}

fn trim_zeros(n: &[u8]) -> &[u8] {
    let mut e = n.len();
    while e > 0 && n[e - 1] == 0 {
        e -= 1;
    }
    &n[..e]
}

pub fn nal_type(n: &[u8]) -> u8 {
    n.first().map(|b| b & 0x1F).unwrap_or(0)
}

pub fn param_sets(data: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let ns = nals(data);
    let sps = ns.iter().find(|n| nal_type(n) == 7)?;
    let pps = ns.iter().find(|n| nal_type(n) == 8)?;
    Some((sps.to_vec(), pps.to_vec()))
}

#[allow(dead_code)]
pub fn has_idr(data: &[u8]) -> bool {
    nals(data).iter().any(|n| nal_type(n) == 5)
}

pub fn to_avcc(data: &[u8], out: &mut Vec<u8>) {
    out.clear();
    for n in nals(data) {
        if matches!(nal_type(n), 7 | 8 | 9) {
            continue;
        }
        out.extend_from_slice(&(n.len() as u32).to_be_bytes());
        out.extend_from_slice(n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_and_convert() {
        let d = [0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 0, 1, 0x65, 9, 9, 9];
        let ns = nals(&d);
        assert_eq!(ns.len(), 3);
        assert_eq!(param_sets(&d).unwrap(), (vec![0x67, 1, 2], vec![0x68, 3]));
        assert!(has_idr(&d));
        let mut o = Vec::new();
        to_avcc(&d, &mut o);
        assert_eq!(o, vec![0, 0, 0, 4, 0x65, 9, 9, 9]);
    }
}
