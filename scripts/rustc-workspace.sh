#!/usr/bin/env bash
# Compiles the library fc_domain with opt-level 1 in a dev build, and passes every
# other call of rustc on as it is (.cargo/config.toml). The random walks spend their
# time in that library, and it is about 7 times as fast so. Cargo can set the level
# only for a whole package. That takes in the 100 test binaries of fc-domain, and each
# build then costs four times as much. The checks of a dev build stay on.
#
# It is bash and not sh, because dash drops a variable whose name has a hyphen, such
# as CARGO_BIN_EXE_factory-core. After a change here, build in a clean target folder:
# cargo does not see it.
case " $* " in
*" --test "* | *" opt-level="*) ;;
*" --crate-name fc_domain "*)
    exec "$@" -C opt-level=1 -C debug-assertions=on -C overflow-checks=on
    ;;
esac
exec "$@"
