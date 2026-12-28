# Run via /bin/sh -c. Production supplies /Library and owner 0; tests use
# a private temporary root. Only descend through trusted directories.
set -eu
umask 022
unset CDPATH
base=$1
owner=$2
action=$3
vendor=$4
product=$5

fail() { printf '%s\n' "$*" >&2; exit 1; }

trusted() {
    [ ! -L "$1" ] || fail "Refusing symlink: $1"
    info=$(/usr/bin/stat -f '%u %Lp' "$1") || fail "Cannot inspect: $1"
    case "$info" in
        "$owner "*[0145][0145]) ;;
        *) fail "Refusing ownership or permissions on: $1" ;;
    esac
    listing=$(/bin/ls -blde "$1") || fail "Cannot inspect ACL: $1"
    case "$listing" in
        *'
'*) fail "Refusing ACL on: $1" ;;
    esac
}

dir() {
    if [ ! -e "$1" ] && [ ! -L "$1" ]; then
        [ "$action" = install ] || fail "No managed override found: $1 is missing"
        /bin/mkdir "$1" || [ -d "$1" ]
    fi
    [ -d "$1" ] || fail "Not a directory: $1"
    trusted "$1"
    cd -P "$1"
}

# /Library has a trusted parent (/) in a supported macOS installation.
[ -d "$base" ] || fail "Not a directory: $base"
trusted "$base"
cd -P "$base"
dir Displays
dir Contents
dir Resources
dir Overrides
dir "DisplayVendorID-$vendor"
dest="DisplayProductID-$product"

case "$action" in
    install)
        if [ -e "$dest" ] || [ -L "$dest" ]; then
            fail "Override already exists: $dest"
        fi
        tmp=$(/usr/bin/mktemp .fosxed.XXXXXX)
        trap '/bin/rm -f "$tmp"' EXIT
        /bin/cat > "$tmp"
        /usr/bin/plutil -extract scale-resolutions xml1 -o /dev/null "$tmp"
        /bin/chmod 0644 "$tmp"
        # link(2) semantics: fails rather than replacing a file or entering a directory.
        /bin/link "$tmp" "$dest"
        ;;
    uninstall)
        [ -f "$dest" ] || fail "No managed override found: $dest"
        trusted "$dest"
        /usr/bin/grep -Fqx '<!-- Managed by fosxed: display override v1 -->' "$dest" ||
            fail "Refusing to remove unmarked override: $dest"
        /bin/rm "$dest"
        ;;
    *) fail "Unknown override operation" ;;
esac
