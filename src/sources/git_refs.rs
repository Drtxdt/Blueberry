//! Linux interactive Git ref snapshots. No reader thread and no idle timer.
//! Any pending event, overflow or error discards the complete snapshot.
use super::ProviderCache;
use nix::sys::{
    inotify::{AddWatchFlags as Mask, InitFlags, Inotify},
    statfs::{self, statfs},
};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

struct Watch {
    fd: Inotify,
    cache: ProviderCache,
    since: Instant,
}

#[derive(Default)]
pub(super) struct Cache {
    root: PathBuf,
    watch: Option<Watch>,
    retry: Option<Instant>,
}

impl Cache {
    pub(super) fn for_root(&mut self, root: PathBuf) -> Option<&mut ProviderCache> {
        if self.root != root {
            self.root = root;
            self.watch = None;
            self.retry = None;
        }
        if self
            .retry
            .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
        {
            return None;
        }
        if self.watch.as_ref().is_none_or(|w| !w.unchanged()) {
            // Arm before Git enumerates refs. Mutations during enumeration
            // cause the next edit to requery instead of extending stale data.
            self.watch = Watch::new(&self.root);
            self.retry = self.watch.is_none().then(Instant::now);
        }
        let watch = self.watch.as_mut()?;
        // Bound reuse even for changes outside the repository (e.g. global
        // configuration), without repeatedly opening inotify descriptors.
        if watch.since.elapsed() >= Duration::from_secs(2) {
            watch.cache.invalidate_all();
            watch.since = Instant::now();
        }
        Some(&mut watch.cache)
    }
}

impl Watch {
    fn new(root: &Path) -> Option<Self> {
        let git = root.join(".git");
        if !git.symlink_metadata().ok()?.is_dir()
            || git.join("commondir").try_exists().ok()?
            || git.join("reftable").try_exists().ok()?
            || !matches!(
                statfs(&git).ok()?.filesystem_type(),
                statfs::EXT4_SUPER_MAGIC
                    | statfs::XFS_SUPER_MAGIC
                    | statfs::BTRFS_SUPER_MAGIC
                    | statfs::TMPFS_MAGIC
                    | statfs::OVERLAYFS_SUPER_MAGIC
            )
        {
            return None;
        }
        let fd = Inotify::init(InitFlags::IN_NONBLOCK | InitFlags::IN_CLOEXEC).ok()?;
        let mask = Mask::IN_ONLYDIR
            | Mask::IN_DONT_FOLLOW
            | Mask::IN_MOVE
            | Mask::IN_CREATE
            | Mask::IN_DELETE
            | Mask::IN_MODIFY
            | Mask::IN_ATTRIB
            | Mask::IN_DELETE_SELF
            | Mask::IN_MOVE_SELF;
        // .git covers packed-refs and swaps of the refs directory. Never
        // recurse through objects, worktrees or symlinks. Fall back to
        // an uncached ref query for complex layouts and large trees.
        fd.add_watch(&git, mask).ok()?;
        let mut dirs = vec![git.join("refs")];
        let mut remaining = 1024usize;
        let start = Instant::now();
        while let Some(dir) = dirs.pop() {
            if start.elapsed() > Duration::from_millis(2) {
                return None;
            }
            fd.add_watch(&dir, mask).ok()?;
            for entry in fs::read_dir(dir).ok()? {
                remaining = remaining.checked_sub(1)?;
                let entry = entry.ok()?;
                let ty = entry.file_type().ok()?;
                if ty.is_dir() {
                    dirs.push(entry.path());
                } else if !ty.is_file() {
                    return None;
                }
            }
        }
        Some(Self {
            fd,
            cache: ProviderCache::new(),
            since: Instant::now(),
        })
    }

    fn unchanged(&self) -> bool {
        matches!(self.fd.read_events(), Err(nix::errno::Errno::EAGAIN))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{self, ProjectQuery};
    use std::collections::BTreeMap;
    use std::os::unix::fs::symlink;

    #[test]
    fn git_ref_watch_invalidates_before_the_next_edit() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let git = root.join(".git");
        let heads = git.join("refs/heads/feature");
        fs::create_dir_all(&heads).unwrap();
        let query = ProjectQuery::new(1, "git", ["switch"], "", root.to_owned(), BTreeMap::new());
        let mut cache = Cache::default();
        let branch = heads.join("topic");
        for operation in ["create", "update", "remove", "pack", "subtree"] {
            let data = cache.for_root(root.to_owned()).unwrap();
            assert!(data.is_empty(), "stale refs after the previous change");
            assert!(data.insert_project(&query, Default::default()));
            assert!(
                cache
                    .for_root(root.to_owned())
                    .unwrap()
                    .get_project(&query)
                    .is_some()
            );
            match operation {
                "create" => fs::write(&branch, "first").unwrap(),
                "update" => fs::write(&branch, "second").unwrap(),
                "remove" => fs::remove_file(&branch).unwrap(),
                "pack" => fs::write(git.join("packed-refs"), "").unwrap(),
                _ => fs::create_dir(heads.join("next")).unwrap(),
            }
        }
        assert!(cache.for_root(root.to_owned()).unwrap().is_empty());
        assert!(
            cache
                .for_root(root.to_owned())
                .unwrap()
                .insert_project(&query, Default::default())
        );
        cache.watch.as_mut().unwrap().since -= Duration::from_secs(3);
        assert!(cache.for_root(root.to_owned()).unwrap().is_empty());
    }

    #[test]
    fn git_ref_watch_avoids_worktree_queries_and_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let refs = root.join(".git/refs");
        fs::create_dir_all(&refs).unwrap();
        let mut cache = Cache::default();
        let mut query = ProjectQuery::new(
            1,
            "git",
            ["checkout", "--"],
            "",
            root.to_owned(),
            BTreeMap::new(),
        );
        assert!(providers::refs_only_root(&query).is_none());
        query.args = vec!["switch".into()];
        query.environment.insert("GIT_DIR".into(), "other".into());
        assert!(providers::refs_only_root(&query).is_none());
        query.environment.clear();
        symlink(root, refs.join("heads")).unwrap();
        let root = providers::refs_only_root(&query).unwrap();
        assert!(cache.for_root(root.clone()).is_none());
        assert!(cache.watch.is_none());
        assert!(cache.for_root(root).is_none());
    }
}
