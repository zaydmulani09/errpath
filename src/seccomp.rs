use libc::sock_filter;

const LD_W_ABS: u16 = 0x20;
const JEQ_K: u16 = 0x15;
const JGE_K: u16 = 0x35;
const RET_K: u16 = 0x06;
const AUDIT_ARCH_X86_64: u32 = 0xc000_003e;
const RET_ALLOW: u32 = 0x7fff_0000;
const RET_TRACE: u32 = 0x7ff0_0000;

fn ins(code: u16, jt: u8, jf: u8, k: u32) -> sock_filter {
    sock_filter { code, jt, jf, k }
}

pub fn trace_filter(nrs: &[i64]) -> Vec<sock_filter> {
    let mut list: Vec<i64> = nrs.to_vec();
    list.sort();
    list.dedup();
    list.truncate(250);
    let n = list.len();
    let allow = 4 + n;
    let mut p = vec![
        ins(LD_W_ABS, 0, 0, 4),
        ins(JEQ_K, 0, (allow - 2) as u8, AUDIT_ARCH_X86_64),
        ins(LD_W_ABS, 0, 0, 0),
        ins(JGE_K, (allow - 4) as u8, 0, 0x4000_0000),
    ];
    for (i, nr) in list.iter().enumerate() {
        p.push(ins(JEQ_K, (n - i) as u8, 0, *nr as u32));
    }
    p.push(ins(RET_K, 0, 0, RET_ALLOW));
    p.push(ins(RET_K, 0, 0, RET_TRACE));
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jumps_land_on_trace_and_allow() {
        let p = trace_filter(&[1, 0, 1, 257]);
        assert_eq!(p.len(), 4 + 3 + 2);
        let allow = p.len() - 2;
        let trace = p.len() - 1;
        assert_eq!(p[allow].k, RET_ALLOW);
        assert_eq!(p[trace].k, RET_TRACE);
        assert_eq!(1 + 1 + p[1].jf as usize, allow);
        assert_eq!(3 + 1 + p[3].jt as usize, allow);
        for i in 4..allow {
            assert_eq!(i + 1 + p[i].jt as usize, trace);
        }
    }
}
