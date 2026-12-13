//! Keeping LibreOffice off the network (sc-12360). A document can name images and other files on web servers, and
//! LibreOffice may fetch some of them when it loads the document. The renderer's pods may reach only the app and R2
//! (the cluster's network policies), and R2 shares Cloudflare's addresses with every site Cloudflare serves, so a
//! document could still reach a server of its author's choosing.
//!
//! A network namespace (`unshare -n`) would cut LibreOffice off, but it needs a capability the pod drops. A seccomp
//! filter needs none: LibreOffice, and every process it starts, may open only Unix sockets (which it uses to talk to
//! itself). Any other socket is refused with `EACCES`, and so is `io_uring`, which can open sockets without the
//! `socket` call. The filter is installed in the child between fork and exec, so the renderer itself is untouched.

use std::io;
use std::os::unix::process::CommandExt;

/// The architecture the filter is written for (`AUDIT_ARCH_*` in `linux/audit.h`): a system call made under any other
/// convention (32-bit calls on x86-64) kills the process.
#[cfg(target_arch = "x86_64")]
const ARCH: u32 = 0xC000_003E;
#[cfg(target_arch = "aarch64")]
const ARCH: u32 = 0xC000_00B7;
/// x32 system calls on x86-64 carry this bit in their number; refused with the rest.
const X32_BIT: u32 = 0x4000_0000;
/// `PR_SET_SECCOMP` (`linux/prctl.h`).
const PR_SET_SECCOMP: libc::c_int = 22;
/// Where `struct seccomp_data` holds the call's number, its architecture and its first argument (low 32 bits).
const NR: u32 = 0;
const ARCH_AT: u32 = 4;
const ARG0: u32 = 16;

fn load(offset: u32) -> libc::sock_filter {
    libc::sock_filter { code: (libc::BPF_LD | libc::BPF_W | libc::BPF_ABS) as u16, jt: 0, jf: 0, k: offset }
}

fn ret(value: u32) -> libc::sock_filter {
    libc::sock_filter { code: (libc::BPF_RET | libc::BPF_K) as u16, jt: 0, jf: 0, k: value }
}

/// Compare the loaded value with `k`: skip `jt` instructions when it holds, `jf` when not. `jge` compares with >=.
fn jump(jge: bool, k: u32, jt: u8, jf: u8) -> libc::sock_filter {
    let op = if jge { libc::BPF_JGE } else { libc::BPF_JEQ };
    libc::sock_filter { code: (libc::BPF_JMP | op | libc::BPF_K) as u16, jt, jf, k }
}

/// The filter: Unix sockets only, no `io_uring`, nothing from another architecture.
fn filter() -> Vec<libc::sock_filter> {
    let deny = libc::SECCOMP_RET_ERRNO | libc::EACCES as u32;
    vec![
        /* 0 */ load(ARCH_AT),
        /* 1 */ jump(false, ARCH, 1, 0),
        /* 2 */ ret(libc::SECCOMP_RET_KILL_PROCESS),
        /* 3 */ load(NR),
        /* 4 */ jump(true, X32_BIT, 5, 0),
        /* 5 */ jump(false, libc::SYS_socket as u32, 0, 2),
        /* 6 */ load(ARG0),
        /* 7 */ jump(false, libc::AF_UNIX as u32, 1, 2),
        /* 8 */ jump(false, libc::SYS_io_uring_setup as u32, 1, 0),
        /* 9 */ ret(libc::SECCOMP_RET_ALLOW),
        /* 10 */ ret(deny),
    ]
}

/// Run `command` (and everything it starts) with no network: only Unix sockets. If the filter can't be installed, the
/// command doesn't start, and spawning it fails with the reason.
pub fn deny(command: &mut std::process::Command) {
    let filter = filter();
    // SAFETY: the closure runs in the child between fork and exec. It allocates nothing and calls only prctl, with a
    // program built before the fork that outlives the call.
    unsafe {
        command.pre_exec(move || {
            let program = libc::sock_fprog { len: filter.len() as u16, filter: filter.as_ptr().cast_mut() };
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::prctl(PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER as libc::c_ulong, &raw const program) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    /// What bash says when it opens `/dev/tcp/127.0.0.1/<port>` (a TCP connection), with or without the filter.
    fn connect(port: u16, filtered: bool) -> String {
        let mut command = std::process::Command::new("bash");
        command.args(["-c", &format!("exec 3<>/dev/tcp/127.0.0.1/{port} && echo connected")]);
        if filtered {
            deny(&mut command);
        }
        let out = command.output().unwrap();
        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
    }

    #[test]
    fn a_filtered_process_opens_no_network_socket() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(connect(port, false).contains("connected"));
        let said = connect(port, true);
        assert!(said.contains("Permission denied") && !said.contains("connected"), "{said}");
    }
}
