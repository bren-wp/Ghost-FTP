use anyhow::Context;
use std::path::{Component, Path};

/// Traverse an explicitly selected Linux directory using pinned descriptors.
/// Do not follow symlinks, enter nested mounts or modify multiply-linked files.
/// Permissions are applied after visiting children, so removing search access
/// from the parent does not prevent the rest of the traversal.
pub fn chmod_recursive(path: &str, mode: u32) -> anyhow::Result<()> {
    use std::ffi::{CString, OsStr};
    use std::fs::{File, Permissions};
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    #[repr(C)]
    struct OpenHow {
        flags: u64,
        mode: u64,
        resolve: u64,
    }

    fn open_child(parent: &File, name: &OsStr, no_mounts: bool) -> anyhow::Result<File> {
        let name = CString::new(name.as_bytes()).context("invalid permission target name")?;
        let flags = libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        let fd = if no_mounts {
            // Linux openat2: NO_XDEV | NO_SYMLINKS | BENEATH. Fail closed on
            // kernels without openat2 rather than falling back to path traversal.
            let how = OpenHow {
                flags: flags as u64,
                mode: 0,
                resolve: 0x01 | 0x04 | 0x08,
            };
            unsafe {
                libc::syscall(
                    libc::SYS_openat2,
                    parent.as_raw_fd(),
                    name.as_ptr(),
                    &how as *const OpenHow,
                    std::mem::size_of::<OpenHow>(),
                )
            }
        } else {
            unsafe {
                libc::openat(parent.as_raw_fd(), name.as_ptr(), flags | libc::O_DIRECTORY)
                    as libc::c_long
            }
        };
        if fd < 0 {
            return Err(std::io::Error::last_os_error()).context("open confined permission target");
        }
        // SAFETY: successful open/openat2 returned a new owned descriptor.
        Ok(unsafe { File::from_raw_fd(fd as libc::c_int) })
    }

    fn visit(file: &File, mode: u32, depth: usize) -> anyhow::Result<()> {
        anyhow::ensure!(
            depth <= 128,
            "recursive permissions exceeded safe traversal depth"
        );
        let meta = file
            .metadata()
            .context("inspect pinned permission target")?;
        anyhow::ensure!(
            meta.is_file() || meta.is_dir(),
            "recursive permissions refuse symbolic links and special filesystem nodes"
        );
        anyhow::ensure!(
            !meta.is_file() || meta.nlink() == 1,
            "recursive permissions refuse multiply-linked files"
        );
        let pinned = format!("/proc/self/fd/{}", file.as_raw_fd());
        if meta.is_dir() {
            for entry in std::fs::read_dir(&pinned).context("read pinned directory")? {
                let entry = entry.context("read directory entry")?;
                let child = open_child(file, &entry.file_name(), true)?;
                visit(&child, mode, depth + 1)?;
            }
        }
        // O_PATH does not allow fchmod. Linux procfs resolves this magic link
        // to the pinned inode, not to the original mutable directory entry.
        std::fs::set_permissions(&pinned, Permissions::from_mode(mode))
            .context("apply permissions to pinned inode")?;
        Ok(())
    }

    anyhow::ensure!(mode <= 0o777, "invalid recursive permission mode");
    let path = Path::new(path);
    anyhow::ensure!(
        path.components().any(|c| matches!(c, Component::Normal(_)))
            && !path.components().any(|c| c == Component::ParentDir),
        "recursive chmod refuses root, empty targets and parent traversal"
    );
    let mut directory = File::open(if path.is_absolute() { "/" } else { "." })
        .context("open permission traversal base")?;
    for component in path.components() {
        if let Component::Normal(name) = component {
            directory = open_child(&directory, name, false)?;
        }
    }
    visit(&directory, mode, 0)
}
