// A linker-signed test image. It never accepts signer messages.
use std::io::Read;
extern "C" {
    fn fcntl(fd: i32, cmd: i32, ...) -> i32;
}
fn main() {
    // SAFETY: F_GETFD (1 on Darwin) takes no third argument and only observes fd validity.
    assert!((3..1024).all(|fd| unsafe { fcntl(fd, 1) } == -1));
    assert!(std::env::vars_os().next().is_none());
    assert_eq!(std::env::args_os().count(), 1);
    std::fs::File::create_new("started").unwrap();
    let mut v = Vec::new();
    std::io::stdin().read_to_end(&mut v).unwrap();
    assert!(v == b"test");
    print!("ok");
}
