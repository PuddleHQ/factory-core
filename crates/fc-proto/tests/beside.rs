//! Where the files beside a worktree are, as its run names them.

use fc_proto::beside;

#[test]
fn a_run_finds_its_files_next_to_the_worktree_of_its_attempt() {
    assert_eq!(beside::from_worktree(2), "../a2-files");
}
