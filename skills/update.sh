#!/bin/sh
set -eu

fail() {
    printf '%s\n' "$1" >&2
    exit 1
}

source_dir=$(CDPATH='' cd "$(dirname "$0")" && pwd -P)
install_root=$(CDPATH='' cd "${FMN_SKILLS_HOME:-$HOME}" && pwd -P)
agents_dir="$install_root/.agents/skills"
claude_dir="$install_root/.claude/skills"

set -- "$source_dir"/forgetmenot-*/SKILL.md
[ -f "$1" ] || fail "No Forgetmenot skills found in $source_dir"

for skill_file do
    skill_dir=${skill_file%/SKILL.md}
    name=${skill_dir##*/}
    installed="$agents_dir/$name"
    link="$claude_dir/$name"

    if [ -L "$installed" ] || { [ -e "$installed" ] && [ ! -d "$installed" ]; }; then
        fail "Expected a skill directory at $installed"
    fi
    if [ -L "$installed/SKILL.md" ] || { [ -e "$installed/SKILL.md" ] && [ ! -f "$installed/SKILL.md" ]; }; then
        fail "Expected a regular file at $installed/SKILL.md"
    fi
    if [ -e "$link" ] && [ ! -L "$link" ]; then
        fail "Move $link aside to install the Claude Code symlink"
    fi
done

staging=''
trap '[ -z "$staging" ] || rm -f "$staging"' EXIT
trap 'exit 1' HUP INT TERM
mkdir -p "$agents_dir" "$claude_dir"

for skill_file do
    skill_dir=${skill_file%/SKILL.md}
    name=${skill_dir##*/}
    installed="$agents_dir/$name"
    mkdir -p "$installed"
    if ! cmp -s "$skill_file" "$installed/SKILL.md"; then
        staging=$(mktemp "$installed/.SKILL.md.XXXXXX")
        cp -p "$skill_file" "$staging"
        mv -f "$staging" "$installed/SKILL.md"
        staging=''
    fi
    ln -sfn "$installed" "$claude_dir/$name"
    printf 'Updated %s\n' "$name"
done
