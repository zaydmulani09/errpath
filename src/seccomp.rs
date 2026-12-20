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
