use anyhow::Result;
use rmcp::ServiceExt;
use secrets_file::FileServer;

use std::{fs::File, os::fd::FromRawFd};

// Called before the runtime allocates descriptors. Duplicate only an inherited fd.
fn inherited() -> Option<File> {
    // SAFETY: fcntl fails for an absent descriptor. The duplicate is newly owned.
    unsafe {
        if libc::fcntl(3, libc::F_GETFD) != 0 {
            return None;
        }
        let fd = libc::fcntl(3, libc::F_DUPFD_CLOEXEC, 4);
        libc::close(3);
        (fd >= 0).then(|| File::from_raw_fd(fd))
    }
}

fn main() -> Result<()> {
    let directory = inherited();
    tokio::runtime::Runtime::new()?.block_on(async {
        FileServer(directory)
            .serve(rmcp::transport::stdio())
            .await?
            .waiting()
            .await?;
        Ok(())
    })
}
