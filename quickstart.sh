#!/usr/bin/env bash
# Sideband quick start: the steps of docs/DEPLOYMENT.md as one script.
#
#   ./quickstart.sh install [--yes]         build Sideband, VaultDB and the web client, then
#                                           install programs, folders and unit templates (steps 1-2).
#                                           --yes: answer its questions yes, for reinstalling (it
#                                           still shows each change and keeps what it replaces)
#   ./quickstart.sh new-service HOST PORT   add a vault served at https://HOST, with VaultDB on
#                                           127.0.0.1:PORT (steps 3-8). The project name is HOST's
#                                           first label: myproject.sideband.example.com -> myproject
#   ./quickstart.sh remove-service HOST     stop serving that vault: its NGINX block, LoginProxy
#                                           entries, units and configuration go; the vault itself,
#                                           its state and its backups stay
#   ./quickstart.sh list-services           list the vaults: host, port, HTTPS, units, last
#                                           backup, realm, and what is missing or not running
#   ./quickstart.sh status-service HOST     check one vault in detail: configuration, folders,
#                                           services, LoginProxy, NGINX and certificate, the site
#                                           itself, backups, recent warnings. Exits 1 on a problem
#   ./quickstart.sh list-users HOST         list who has joined that vault: handle, kind, whether
#                                           an administrator, since when, and UUID; and entries of
#                                           the configuration's admins that do nothing
#
# Run it from the Sideband checkout as your own user: it uses sudo where root is needed. It
# asks before every change (install --yes: without asking), shows the difference before replacing a file, and keeps what it
# replaces in /var/backups/sideband-quickstart/<time>/. It never deletes a vault or its state.
# Running it again is safe: what is already in place is checked and left alone.
#
# NGINX and LoginProxy must already be installed and running (LoginProxy's docs/DEPLOYMENT.md).
#
# Environment:
#   VAULTDB_SRC        the VaultDB checkout (default: ../vaultdb, next to this checkout)
#   LOGINPROXY_CONFIG  LoginProxy's configuration (default: /etc/loginproxy/loginproxy.yaml)
#   NGINX_DIR          NGINX's configuration (default: /etc/nginx). A vault's server block goes
#                      in sites-available/, in the file named after HOST without its first label

set -Eeuo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
VAULTDB_SRC=${VAULTDB_SRC:-$ROOT/../vaultdb}
LOGINPROXY_CONFIG=${LOGINPROXY_CONFIG:-/etc/loginproxy/loginproxy.yaml}
NGINX_DIR=${NGINX_DIR:-/etc/nginx}
BACKUP_ROOT=/var/backups/sideband-quickstart
BACKUP_DIR=$BACKUP_ROOT/$(date +%Y%m%d-%H%M%S)
YES=0 # install --yes

if [[ -t 1 ]]; then
  B=$'\e[1m' RED=$'\e[31m' YEL=$'\e[33m' GRN=$'\e[32m' N=$'\e[0m'
else
  B='' RED='' YEL='' GRN='' N=''
fi

# --- Output and questions -------------------------------------------------------------------

step() { printf '\n%s== %s%s\n' "$B" "$*" "$N"; }
info() { printf '   %s\n' "$*"; }
ok() { printf '   %sok%s %s\n' "$GRN" "$N" "$*"; }
warn() { printf '   %swarning:%s %s\n' "$YEL" "$N" "$*" >&2; }
die() {
  printf '%serror:%s %s\n' "$RED" "$N" "$*" >&2
  exit 1
}
indent() { sed 's/^/     /'; }

usage() {
  sed -n '2,/^$/s/^# \{0,1\}//p' "${BASH_SOURCE[0]}"
  exit "${1:-2}"
}

# confirm QUESTION [no]: yes or no from the terminal; anything but yes is no. With --yes the
# answer is yes without asking, or no when the second argument is "no": a question about undoing
# something that may have been done on purpose.
confirm() {
  local a
  if ((YES)); then
    if [[ ${2:-} == no ]]; then
      printf '   %s?%s %s %sno (--yes leaves it as it is)%s\n' "$B" "$N" "$1" "$B" "$N"
      return 1
    fi
    printf '   %s?%s %s %syes (--yes)%s\n' "$B" "$N" "$1" "$B" "$N"
    return 0
  fi
  read -r -p "   ${B}?${N} $1 [y/N] " a </dev/tty || {
    echo
    return 1
  }
  [[ $a =~ ^[Yy]([Ee][Ss])?$ ]]
}

# ask QUESTION [DEFAULT]: prints the answer.
ask() {
  local a
  read -r -p "   ${B}?${N} $1${2:+ [$2]}: " a </dev/tty || true
  printf '%s' "${a:-${2:-}}"
}

# --- Running things -------------------------------------------------------------------------

show() {
  printf '   %s+%s' "$B" "$N"
  printf ' %q' "$@"
  printf '\n'
}
run() {
  show "$@"
  "$@"
}
# As root, without echoing (for looking, not changing).
sudo_() { if ((EUID == 0)); then "$@"; else sudo "$@"; fi; }
# As root, echoed (for changes).
srun() { if ((EUID == 0)); then run "$@"; else run sudo "$@"; fi; }
as_user() {
  local u=$1
  shift
  run sudo -u "$u" -- "$@"
}
have() { command -v "$1" >/dev/null || [[ -x /usr/sbin/$1 || -x /usr/local/sbin/$1 ]]; }
unit_active() { systemctl is-active --quiet "$1"; }
unit_enabled() { systemctl is-enabled --quiet "$1" 2>/dev/null; }
ver_ge() { [[ $(printf '%s\n%s\n' "$2" "$1" | sort -V | head -n1) == "$2" ]]; }

# --- Files and folders ----------------------------------------------------------------------

# backup PATH [move]: copy (or move) PATH under $BACKUP_DIR, keeping its full path.
backup() {
  local p=$1 how=${2:-copy}
  srun install -d -m 0700 "$BACKUP_ROOT"
  srun install -d -m 0700 "$BACKUP_DIR$(dirname "$p")"
  if [[ $how == move ]]; then srun mv "$p" "$BACKUP_DIR$p"; else srun cp -a "$p" "$BACKUP_DIR$p"; fi
  info "the previous one is kept as $BACKUP_DIR$p"
}

show_diff() { # INSTALLED NEW
  if grep -Iq . "$2" 2>/dev/null; then
    sudo_ diff -u --label "$1 (installed)" --label "$1 (new)" "$1" "$2" | indent || true
  else
    sudo_ stat -c '%s bytes, %y' "$1" | sed 's/^/     installed: /'
    stat -c '%s bytes, %y' "$2" | sed 's/^/     new:       /'
  fi
}

# check_perms PATH MODE OWNER GROUP: offer to fix a different mode or owner.
check_perms() {
  local p=$1 want="${2#0} $3 $4" have
  have=$(sudo_ stat -c '%a %U %G' "$p")
  [[ $have == "$want" ]] && return 0
  warn "$p is $have; the guide has ${2} $3:$4"
  if confirm "Set $p to mode $2, owner $3:$4? (Say no if you changed it on purpose, e.g. for isolated vaults.)" no; then
    srun chown "$3:$4" "$p"
    srun chmod "$2" "$p"
  fi
}

# ensure_dir PATH MODE OWNER GROUP
ensure_dir() {
  if sudo_ test -d "$1"; then
    ok "$1 exists"
    check_perms "$@"
    return 0
  fi
  if sudo_ test -e "$1"; then die "$1 exists and is not a folder"; fi
  confirm "Create $1 ($2 $3:$4)?" || die "$1 is needed"
  srun install -d -m "$2" -o "$3" -g "$4" "$1"
}

# put_file SRC DEST MODE OWNER GROUP: install SRC as DEST, asking first. Sets PUT to
# new, replaced, same (already identical) or kept (the user said no).
PUT=''
put_file() {
  local src=$1 dest=$2 mode=$3 owner=$4 group=$5
  if sudo_ test -e "$dest"; then
    if sudo_ cmp -s "$src" "$dest"; then
      PUT=same
      ok "$dest is up to date"
      check_perms "$dest" "$mode" "$owner" "$group"
      return 0
    fi
    info "$dest exists and differs from the new one:"
    show_diff "$dest" "$src"
    if ! confirm "Replace $dest?"; then
      PUT=kept
      info "kept $dest as it is"
      return 0
    fi
    backup "$dest"
    PUT=replaced
  else
    if ! confirm "Install $dest ($mode $owner:$group)?"; then
      PUT=kept
      return 0
    fi
    PUT=new
  fi
  srun install -m "$mode" -o "$owner" -g "$group" "$src" "$dest"
}

# --- Common checks --------------------------------------------------------------------------

preflight() {
  [[ $(uname -s) == Linux ]] || die "Sideband's units and paths are for Linux"
  have systemctl || die "systemd is needed"
  [[ -f $ROOT/deploy/sideband.toml.example ]] || die "run this from the Sideband checkout"
  if ((EUID != 0)); then
    have sudo || die "sudo is needed"
    info "sudo is used for the changes; it may ask for your password once."
    sudo -v
  else
    have sudo || die "sudo is needed (to run commands as the users sideband and loginproxy)"
  fi
  TMP=$(mktemp -d)
  trap 'rm -rf "$TMP"' EXIT
}

check_neighbours() {
  have nginx || warn "NGINX isn't installed: new-service needs it"
  if ! id loginproxy &>/dev/null; then
    warn "there is no user loginproxy: install LoginProxy first (its docs/DEPLOYMENT.md)"
  fi
  [[ -f /etc/nginx/snippets/loginproxy-common.conf ]] ||
    warn "/etc/nginx/snippets/loginproxy-common.conf is missing: it comes with LoginProxy's NGINX setup"
}

# --- install --------------------------------------------------------------------------------

RESTART_SB=0 RESTART_VD=0

build() {
  step "1. Build"
  local sb=$ROOT/target/release/sideband vd=$VAULTDB_SRC/target/release/vaultdb
  local web=$ROOT/web/dist/index.html f all=1
  for f in "$sb" "$vd" "$web"; do
    if [[ -e $f ]]; then
      info "found $f (built $(date -r "$f" '+%F %R'))"
    else
      info "missing $f"
      all=0
    fi
  done
  if ((all)); then
    confirm "Rebuild them from the checkouts first?" || return 0
  else
    confirm "Build them now, as $(id -un)?" || die "nothing to install: build first (docs/DEPLOYMENT.md, step 1)"
  fi
  [[ -d $VAULTDB_SRC ]] || die "no VaultDB checkout at $VAULTDB_SRC (set VAULTDB_SRC)"
  if ((EUID == 0)); then warn "building as root: target/ and web/node_modules/ will belong to root"; fi
  have cargo || die "cargo not found: install Rust >= 1.91 (rustup.rs)"
  local v
  v=$(rustc --version | awk '{print $2}')
  ver_ge "$v" 1.91 || die "Rust $v is too old: VaultDB needs 1.91 or newer"
  have npm || die "npm not found: install Node 24"
  v=$(node --version)
  ver_ge "${v#v}" 24 || warn "Node ${v#v}: the web client is built with Node 24"
  (cd "$ROOT" && run cargo build --release -p sideband)
  (cd "$ROOT/web" && run npm ci && run npm run build)
  (cd "$VAULTDB_SRC" && run cargo build --release -p vaultdb-cli)
  for f in "$sb" "$vd" "$web"; do [[ -e $f ]] || die "the build did not produce $f"; done
}

users() {
  step "Users and groups"
  if id sideband &>/dev/null; then
    ok "user sideband exists"
  else
    confirm "Create the system user sideband (and its group; home /var/lib/sideband, no login)?" ||
      die "Sideband and VaultDB run as the user sideband"
    srun useradd --system --user-group --home /var/lib/sideband --shell /usr/sbin/nologin sideband
  fi
  getent group sideband >/dev/null || die "there is no group sideband"

  if ! id loginproxy &>/dev/null; then
    warn "no user loginproxy: after installing LoginProxy, run this again to let it reach Sideband"
  elif id -nG loginproxy | tr ' ' '\n' | grep -qx sideband; then
    ok "loginproxy is in the group sideband"
  else
    info "LoginProxy reaches Sideband's sockets through the group sideband; nothing else may."
    if confirm "Add the user loginproxy to the group sideband?"; then
      srun usermod -aG sideband loginproxy
      info "LoginProxy picks this up when it restarts (new-service offers to restart it)."
    fi
  fi

  local m members
  members=$(getent group sideband | cut -d: -f4)
  for m in ${members//,/ }; do
    if [[ $m != loginproxy ]]; then
      warn "$m is in the group sideband: it can reach every vault's socket and act as anyone"
    fi
  done
}

programs() {
  step "2. Programs"
  put_file "$ROOT/target/release/sideband" /usr/local/bin/sideband 0755 root root
  if [[ $PUT == replaced ]]; then RESTART_SB=1; fi
  put_file "$VAULTDB_SRC/target/release/vaultdb" /usr/local/bin/vaultdb 0755 root root
  if [[ $PUT == replaced ]]; then RESTART_VD=1; fi
  put_file "$ROOT/deploy/sideband-backup" /usr/local/bin/sideband-backup 0755 root root
  put_file "$ROOT/deploy/sideband-purge" /usr/local/bin/sideband-purge 0755 root root
}

web_client() {
  step "Web client"
  local src=$ROOT/web/dist dest=/usr/local/share/sideband/web
  ensure_dir /usr/local/share/sideband 0755 root root
  if sudo_ test -e "$dest"; then
    if sudo_ diff -rq "$src" "$dest" >/dev/null 2>&1; then
      ok "$dest is up to date"
      web_perms "$dest"
      return 0
    fi
    info "$dest differs from $src:"
    { sudo_ diff -rq "$src" "$dest" || true; } | head -n 20 | indent
    confirm "Replace the web client in $dest? (Takes effect without a restart.)" || return 0
    if sudo_ test -e "$dest.new"; then die "$dest.new exists: a leftover? Look at it and remove it"; fi
    srun cp -r "$src" "$dest.new"
    srun chmod -R u=rwX,go=rX "$dest.new"
    backup "$dest" move
    srun mv "$dest.new" "$dest"
  else
    confirm "Install the web client in $dest?" || return 0
    srun cp -r "$src" "$dest"
    srun chmod -R u=rwX,go=rX "$dest"
  fi
}

# web_perms DEST: the server (user sideband) must read every file of the web client. A copy
# made under a strict umask (077) is readable by root only: offer to fix it.
web_perms() {
  local bad
  bad=$(sudo_ find "$1" ! -perm -o+r -print -quit)
  [[ -z $bad ]] && return 0
  warn "$bad and maybe more are not readable by others (copied under a strict umask?): the server can't read them"
  if confirm "Make everything in $1 readable (chmod -R u=rwX,go=rX)?"; then
    srun chmod -R u=rwX,go=rX "$1"
  fi
}

folders() {
  step "Folders"
  ensure_dir /etc/sideband 0750 root sideband
  ensure_dir /srv/sideband 0700 sideband sideband
  ensure_dir /var/lib/sideband 0700 sideband sideband
}

units() {
  step "systemd unit templates"
  local f changed=0
  for f in "$ROOT"/deploy/systemd/*@.service "$ROOT"/deploy/systemd/*@.timer; do
    put_file "$f" "/etc/systemd/system/$(basename "$f")" 0644 root root
    case $PUT in
    new) changed=1 ;;
    replaced)
      changed=1
      case $f in
      */sideband@.service) RESTART_SB=1 ;;
      */sideband-vaultdb@.service) RESTART_VD=1 ;;
      esac
      ;;
    esac
  done
  if ((changed)); then srun systemctl daemon-reload; fi
}

offer_restarts() {
  local -a running
  if ((RESTART_VD)); then
    mapfile -t running < <(systemctl list-units --state=active --plain --no-legend 'sideband-vaultdb@*' | awk '{print $1}')
    if ((${#running[@]})); then
      info "running with the previous VaultDB: ${running[*]}"
      if confirm "Restart them now?"; then srun systemctl restart "${running[@]}"; fi
    fi
  fi
  if ((RESTART_SB)); then
    mapfile -t running < <(systemctl list-units --state=active --plain --no-legend 'sideband@*' | awk '{print $1}')
    if ((${#running[@]})); then
      info "running with the previous Sideband: ${running[*]}"
      if confirm "Restart them now? (Each finishes any publication a crash interrupted.)"; then
        srun systemctl restart "${running[@]}"
      fi
    fi
  fi
}

cmd_install() {
  preflight
  step "Before installing"
  check_neighbours
  build
  users
  programs
  web_client
  folders
  units
  offer_restarts
  step "Done"
  info "Next, for each vault: ./quickstart.sh new-service HOST PORT"
  info "e.g.  ./quickstart.sh new-service myproject.sideband.example.com 8765"
}

# --- new-service ----------------------------------------------------------------------------

DOMAIN='' P='' PORT='' REALM='' SITE='' TLS='' CONFIG_CHANGED=0 NEED_TLS=0

# The LoginProxy entries for project $P with realm $1, from deploy/loginproxy-sideband.yaml.
loginproxy_snippet() {
  local realm=$1
  sed -e "s/^  myproject:\$/  $realm:/" \
    -e "s/realm: myproject\$/realm: $realm/" \
    -e "s#realms/myproject\.sqlite#realms/$realm.sqlite#" \
    -e "s/myproject/$P/g" \
    "$ROOT/deploy/loginproxy-sideband.yaml"
}

# merge_yaml SNIPPET < LIVE > MERGED: adds each entry of SNIPPET's top-level sections
# (realms, session_scopes, applications, routes) to LIVE, at the end of the same section and
# in LIVE's indentation, unless LIVE already has an entry of that name. Comments and the rest
# of LIVE are kept as they are. Reports on stderr; exits 3 if LIVE is not in block style.
merge_yaml() {
  awk -v tmpl="$1" '
  function spaces(n,   s) { s = ""; while (n-- > 0) s = s " "; return s }
  function block(s, ind,   j, line, lead) {
    for (j = 1; j <= nb[s]; j++) {
      line = blk[s, j]
      if (line == "") { print ""; continue }
      match(line, /^ */); lead = RLENGTH
      print spaces(int(lead / 2) * ind) substr(line, lead + 1)
    }
  }
  BEGIN {
    cur = ""
    while ((getline line < tmpl) > 0) {
      if (line ~ /^[A-Za-z_][A-Za-z0-9_]*:/) {
        cur = line; sub(/:.*/, "", cur); order[++ns] = cur; nb[cur] = 0; continue
      }
      if (cur == "" || line ~ /^#/) continue
      if (line ~ /^[ \t]*$/) { if (nb[cur] > 0) blk[cur, ++nb[cur]] = ""; continue }
      blk[cur, ++nb[cur]] = line
      if (!(cur in key) && line ~ /^  [^ #]/) { k = line; sub(/^ +/, "", k); sub(/:.*/, "", k); key[cur] = k }
    }
    for (i = 1; i <= ns; i++) { s = order[i]; while (nb[s] > 0 && blk[s, nb[s]] == "") nb[s]-- }
  }
  { L[++n] = $0 }
  END {
    cs = ""
    for (i = 1; i <= n; i++) {
      line = L[i]
      if (line ~ /^[ \t]*$/ || line ~ /^#/) continue
      if (line ~ /^[^ \t]/) {
        cs = ""
        if (line ~ /^[A-Za-z_][A-Za-z0-9_]*:/) {
          cs = line; sub(/:.*/, "", cs)
          rest = line; sub(/^[^:]*:[ \t]*/, "", rest)
          hdr[cs] = i; last[cs] = i
          if (rest != "" && rest !~ /^#/) flow[cs] = 1
        }
        continue
      }
      if (cs == "") continue
      last[cs] = i
      if (!(cs in ind) && line !~ /^[ \t]*#/) { match(line, /^ */); ind[cs] = RLENGTH }
    }
    for (i = 1; i <= ns; i++) {
      s = order[i]
      if (!(s in hdr)) { append[s] = 1; print "add  " s "." key[s] > "/dev/stderr"; continue }
      if (s in flow) { print "the section " s " is not in block style: merge by hand" > "/dev/stderr"; bad = 1; continue }
      if (!(s in ind)) ind[s] = 2
      target = spaces(ind[s]) key[s] ":"
      found = 0
      for (j = hdr[s] + 1; j <= last[s]; j++) {
        if (substr(L[j], 1, length(target)) == target) {
          c = substr(L[j], length(target) + 1, 1)
          if (c == "" || c == " " || c == "\t") found = 1
        }
      }
      if (found) { print "keep " s "." key[s] " (already there)" > "/dev/stderr"; continue }
      ins[last[s]] = s
      print "add  " s "." key[s] > "/dev/stderr"
    }
    if (bad) exit 3
    for (i = 1; i <= n; i++) { print L[i]; if (i in ins) block(ins[i], ind[ins[i]]) }
    for (i = 1; i <= ns; i++) { s = order[i]; if (s in append) { print ""; print s ":"; block(s, 2) } }
  }'
}

# parse_host HOST: sets DOMAIN, P (the project name: HOST's first label) and SITE (the rest).
parse_host() {
  DOMAIN=${1,,}
  [[ $DOMAIN =~ ^([a-z0-9]([a-z0-9-]*[a-z0-9])?\.)+[a-z]([a-z0-9-]*[a-z0-9])?$ ]] ||
    die "not a host name: $1"
  P=${DOMAIN%%.*}
  SITE=${DOMAIN#*.}
  [[ $SITE == *.* ]] || die "the host name needs three labels or more: project.domain.tld"
  [[ $P =~ ^[a-z0-9]+(-[a-z0-9]+)*$ ]] ||
    die "the project name '$P' (the host name's first label) must be lowercase letters, digits and -"
}

new_service_args() {
  (($# == 2)) || usage
  parse_host "$1"
  PORT=$2
  if ! [[ $PORT =~ ^[0-9]+$ ]] || ((PORT < 1024 || PORT > 65535)); then
    die "the VaultDB port must be a number from 1024 to 65535"
  fi
}

new_service_checks() {
  step "Before adding the vault"
  local f
  for f in /usr/local/bin/sideband /usr/local/bin/vaultdb /usr/local/bin/sideband-backup \
    /etc/systemd/system/sideband@.service /etc/systemd/system/sideband-vaultdb@.service \
    /etc/systemd/system/sideband-backup@.service /etc/systemd/system/sideband-backup@.timer; do
    [[ -e $f ]] || die "$f is missing: run ./quickstart.sh install first"
  done
  id sideband &>/dev/null || die "there is no user sideband: run ./quickstart.sh install first"
  sudo_ test -d /etc/sideband || die "/etc/sideband is missing: run ./quickstart.sh install first"
  check_neighbours

  local env=/etc/sideband/$P.env current='' others
  if sudo_ test -e "$env"; then
    current=$(sudo_ sed -n 's/^VAULTDB_PORT=//p' "$env")
    info "the vault $P already has a configuration: what is in place is checked, what is missing added"
    if [[ $current != "$PORT" ]]; then
      warn "$env has VaultDB on port $current, not $PORT"
    fi
  fi
  others=$(sudo_ find /etc/sideband -maxdepth 1 -name '*.env' ! -name "$P.env" \
    -exec grep -lx "VAULTDB_PORT=$PORT" {} + 2>/dev/null || true)
  [[ -z $others ]] || die "port $PORT is already used by: $others (list: grep VAULTDB_PORT /etc/sideband/*.env)"
  if [[ -n $(ss -Hltn "sport = :$PORT" 2>/dev/null) ]]; then
    if [[ $current == "$PORT" ]] && unit_active "sideband-vaultdb@$P"; then
      ok "port $PORT is this vault's running VaultDB"
    else
      die "something already listens on port $PORT (ss -ltnp 'sport = :$PORT')"
    fi
  else
    ok "port $PORT is free"
  fi

  step "New vault $P"
  cat <<EOF
   host name      https://$DOMAIN
   project name   $P   (names the folders, units, LoginProxy entries and the cookie; final)
   VaultDB        127.0.0.1:$PORT
   vault          /srv/sideband/$P
   configuration  /etc/sideband/$P.toml, /etc/sideband/$P.env
   units          sideband-vaultdb@$P, sideband@$P, sideband-backup@$P.timer
   LoginProxy     realm (asked), scope, application and route sideband-$P in $LOGINPROXY_CONFIG
   NGINX          a server block for $DOMAIN, plain HTTP until you run certbot,
                  in $NGINX_DIR/sites-available/$SITE
EOF
  confirm "Go on? (Each change is asked for again.)" || exit 0
}

vault_config() {
  step "3. Configuration and vault folder"
  local toml=/etc/sideband/$P.toml env=/etc/sideband/$P.env tp ep
  ensure_dir "/srv/sideband/$P" 0700 sideband sideband
  sed -e "s/myproject/$P/g" -e "s/8765/$PORT/" "$ROOT/deploy/sideband.toml.example" >"$TMP/$P.toml"
  sed -e "s/8765/$PORT/" "$ROOT/deploy/sideband.env.example" >"$TMP/$P.env"
  put_file "$TMP/$P.toml" "$toml" 0640 root sideband
  if [[ $PUT == replaced ]]; then CONFIG_CHANGED=1; fi
  put_file "$TMP/$P.env" "$env" 0640 root sideband
  if [[ $PUT == replaced ]]; then CONFIG_CHANGED=1; fi
  if ! sudo_ test -e "$toml" || ! sudo_ test -e "$env"; then die "the vault needs both $toml and $env"; fi

  tp=$(sudo_ sed -n 's/^url *= *"http:\/\/127\.0\.0\.1:\([0-9]*\).*/\1/p' "$toml")
  ep=$(sudo_ sed -n 's/^VAULTDB_PORT=//p' "$env")
  if [[ $tp != "$ep" ]]; then
    warn "the ports differ: $tp in $toml, $ep in $env; Sideband won't reach VaultDB"
  fi
  if sudo_ grep -q '^[[:space:]]*\[dev\]' "$toml"; then
    warn "$toml has a [dev] section: on this server it lets anyone act as one user without signing in. Remove it."
  fi
  info "channels (default: general) and limits are set in $toml"
  if confirm "Edit $toml now, before the first start?"; then
    if ((EUID == 0)); then run "${EDITOR:-vi}" "$toml"; else run sudoedit "$toml"; fi
    CONFIG_CHANGED=1
  fi
}

start_vault() {
  step "4. Start VaultDB and Sideband"
  local u sock=/run/sideband/$P/http.sock i
  for u in "sideband-vaultdb@$P" "sideband@$P"; do
    if unit_active "$u"; then
      ok "$u is running"
      if ! unit_enabled "$u" && confirm "Enable $u, so it starts at boot?"; then srun systemctl enable "$u"; fi
      if ((CONFIG_CHANGED)) && confirm "Its configuration changed: restart $u?"; then
        srun systemctl restart "$u"
      fi
    else
      confirm "Enable and start $u?" || die "the vault needs $u"
      srun systemctl enable --now "$u"
    fi
  done

  info "waiting for $sock (Sideband waits up to a minute for VaultDB)"
  for ((i = 0; i < 75; i++)); do
    if sudo_ test -S "$sock"; then break; fi
    sleep 1
  done
  if ! sudo_ test -S "$sock"; then
    sudo_ journalctl -u "sideband-vaultdb@$P" -u "sideband@$P" -n 30 --no-pager | indent
    die "Sideband did not start serving on $sock: see the log above"
  fi
  as_user sideband /usr/local/bin/sideband check --config "/etc/sideband/$P.toml" ||
    warn "sideband check failed: see docs/DEPLOYMENT.md, Troubleshooting"
  sudo_ journalctl -u "sideband@$P" -n 10 --no-pager | indent
  [[ $(sudo_ stat -c '%a %U %G' "$sock") == "660 sideband sideband" ]] ||
    warn "$sock is $(sudo_ stat -c '%a %U %G' "$sock"); it should be 660 sideband sideband"
  [[ $(sudo_ stat -c '%a %U %G' "/run/sideband/$P") == "750 sideband sideband" ]] ||
    warn "/run/sideband/$P should be 750 sideband sideband"
  ok "Sideband serves the vault $P on $sock"
}

# True if LoginProxy runs without the group sideband (it was added after LoginProxy started).
loginproxy_lacks_group() {
  local pid gid
  pid=$(systemctl show -p MainPID --value loginproxy 2>/dev/null) || return 1
  [[ $pid =~ ^[1-9][0-9]*$ ]] || return 1
  gid=$(getent group sideband | cut -d: -f3)
  ! sed -n 's/^Groups:[[:space:]]*//p' "/proc/$pid/status" | tr -s ' \t' '\n' | grep -qx "$gid"
}

# write_loginproxy CONFIG MERGED: stage MERGED next to CONFIG, check it as LoginProxy would,
# and only then put it in place.
write_loginproxy() {
  local cfg=$1 new=$2 staged=$1.quickstart-new m o g
  read -r m o g < <(sudo_ stat -c '%a %U %G' "$cfg")
  if sudo_ test -e "$staged"; then die "$staged exists: a leftover? Look at it and remove it"; fi
  srun install -m "$m" -o "$o" -g "$g" "$new" "$staged"
  if ! as_user loginproxy loginproxy -check -config "$staged"; then
    warn "LoginProxy refuses the merged configuration; $cfg is unchanged"
    srun rm -f "$staged" # the file this function just staged
    return 1
  fi
  backup "$cfg"
  srun mv "$staged" "$cfg"
}

loginproxy_step() {
  step "5. LoginProxy"
  local cfg=$LOGINPROXY_CONFIG realm name changed=0 restart=0
  if ! id loginproxy &>/dev/null || ! sudo_ test -f "$cfg"; then
    warn "LoginProxy isn't installed here (no user loginproxy, or no $cfg)."
    info "Merge these entries into its configuration by hand, then restart it:"
    loginproxy_snippet "$P" | indent
    return 0
  fi
  info "A realm is the vault's membership: everyone with an account in it sees everything."
  info "Name an existing realm to give this vault exactly that realm's accounts."
  realm=$(ask "LoginProxy realm for this vault" "$P")
  [[ $realm =~ ^[a-z0-9][a-z0-9_-]*$ ]] || die "not a realm name: $realm"

  loginproxy_snippet "$realm" >"$TMP/lp-snippet.yaml"
  sudo_ cat "$cfg" >"$TMP/lp-live.yaml"
  if ! merge_yaml "$TMP/lp-snippet.yaml" <"$TMP/lp-live.yaml" >"$TMP/lp-merged.yaml" 2>"$TMP/lp-report"; then
    indent <"$TMP/lp-report"
    warn "can't merge into $cfg automatically. Add these entries by hand:"
    indent <"$TMP/lp-snippet.yaml"
  else
    indent <"$TMP/lp-report"
    if grep -q '^keep sess\|^keep appl\|^keep rout' "$TMP/lp-report"; then
      info "entries already there are left as they are: compare them with deploy/loginproxy-sideband.yaml"
    fi
    if cmp -s "$TMP/lp-live.yaml" "$TMP/lp-merged.yaml"; then
      ok "$cfg already has this vault's entries"
    else
      diff -u --label "$cfg" --label "$cfg (new)" "$TMP/lp-live.yaml" "$TMP/lp-merged.yaml" | indent || true
      if confirm "Write these entries into $cfg? (It is checked with loginproxy -check first.)"; then
        if write_loginproxy "$cfg" "$TMP/lp-merged.yaml"; then changed=1; fi
      fi
    fi
  fi

  if ((changed)); then restart=1; fi
  if loginproxy_lacks_group; then
    info "LoginProxy was started before it joined the group sideband: it can't reach the socket yet."
    restart=1
  fi
  if ((restart)); then
    warn "LoginProxy has no reload: restarting it briefly interrupts every application behind it."
    if confirm "Check the configuration and restart LoginProxy now?"; then
      as_user loginproxy loginproxy -check -config "$cfg" && srun systemctl restart loginproxy
    fi
  else
    ok "LoginProxy needs no restart"
  fi

  if confirm "Create a LoginProxy account in the realm $realm now (for you, or the first member)?"; then
    name=$(ask "Account name" "$(id -un)")
    if sudo -u loginproxy loginproxyctl user show --realm "$realm" "$name" &>/dev/null; then
      ok "$name already has an account in $realm"
    else
      as_user loginproxy loginproxyctl user create --realm "$realm" "$name" ||
        warn "the account was not created (is LoginProxy running with the new configuration?)"
    fi
  fi
  REALM=$realm
}

# cert_in_use FILE: true if FILE names a certificate that covers $DOMAIN (also a wildcard).
cert_in_use() {
  local c
  have openssl || return 1
  while read -r c; do
    if sudo_ test -f "$c" &&
      sudo_ openssl x509 -in "$c" -noout -checkhost "$DOMAIN" 2>/dev/null | grep -q 'does match'; then
      return 0
    fi
  done < <(sudo_ sed -n 's/^[[:space:]]*ssl_certificate[[:space:]]\{1,\}\([^;]*\);.*/\1/p' "$1")
  return 1
}

nginx_step() {
  step "6. NGINX"
  local file=$NGINX_DIR/sites-available/$SITE link=$NGINX_DIR/sites-enabled/$SITE
  local others put=same linked=0 name_re=${DOMAIN//./\\.} addr
  if ! have nginx; then
    warn "NGINX isn't installed: skipped. Add the block of deploy/nginx/sideband.conf to $file by hand."
    return 0
  fi
  sudo_ test -d "$NGINX_DIR/sites-available" || die "$NGINX_DIR/sites-available is missing (set NGINX_DIR)"
  [[ -f $NGINX_DIR/snippets/loginproxy-common.conf ]] ||
    warn "$NGINX_DIR/snippets/loginproxy-common.conf is missing: the server block includes it"
  sudo_ grep -rqsE '^[[:space:]]*upstream[[:space:]]+loginproxy' "$NGINX_DIR" ||
    warn "no 'upstream loginproxy' in $NGINX_DIR: install LoginProxy's deploy/nginx/loginproxy.conf"
  sudo_ grep -qsE 'include[[:space:]][^;]*sites-enabled' "$NGINX_DIR/nginx.conf" ||
    warn "$NGINX_DIR/nginx.conf doesn't seem to include sites-enabled/: the site may not be loaded"

  # grep -r doesn't follow the links in sites-enabled/, so each file is seen once.
  others=$(sudo_ grep -rlsE "server_name[^;]*[[:space:]]$name_re([[:space:];]|\$)" "$NGINX_DIR" |
    grep -vx "$file" || true)
  if [[ -n $others ]]; then
    warn "$DOMAIN is already a server_name in: ${others//$'\n'/ }"
    confirm "Go on anyway? (Two server blocks for one name conflict.)" || return 0
  fi

  if sudo_ test -f "$file" && sudo_ grep -qE "server_name[^;]*[[:space:]]$name_re([[:space:];]|\$)" "$file"; then
    ok "$file already has a server block for $DOMAIN: left as it is"
    sudo_ grep -q "X-Gateway-Route[[:space:]]\{1,\}sideband-$P;" "$file" ||
      warn "$file has no 'proxy_set_header X-Gateway-Route sideband-$P;': compare it with deploy/nginx/sideband.conf"
  else
    {
      if sudo_ test -f "$file"; then
        sudo_ cat "$file"
        printf '\n'
      fi
      printf '# Sideband, vault %s (added by quickstart.sh on %s)\n' "$P" "$(date +%F)"
      awk '/^server/ { on = 1 } on' "$ROOT/deploy/nginx/sideband.conf" |
        sed -e 's/myproject\.sideband\.example\.com/@HOST@/g' -e "s/myproject/$P/g" -e "s/@HOST@/$DOMAIN/g"
    } >"$TMP/nginx-site"
    put_file "$TMP/nginx-site" "$file" 0644 root root
    put=$PUT
    if [[ $put == kept ]]; then
      warn "NGINX not changed: add the block of deploy/nginx/sideband.conf to $file by hand"
      return 0
    fi
  fi

  if sudo_ test -L "$link"; then
    if [[ $(sudo_ readlink -f "$link") == "$(sudo_ readlink -f "$file")" ]]; then
      ok "$link is enabled"
    else
      warn "$link points elsewhere ($(sudo_ readlink "$link")): left as it is"
    fi
  elif sudo_ test -e "$link"; then
    warn "$link is a file, not a link to $file: left as it is"
  elif confirm "Enable the site: link $link to $file?"; then
    srun ln -s "$file" "$link"
    linked=1
  fi

  if [[ $put == new || $put == replaced ]] || ((linked)); then
    if srun nginx -t; then
      if confirm "Reload NGINX?"; then srun systemctl reload nginx; fi
    else
      warn "NGINX refuses the configuration; it still runs the previous one"
      if [[ $put == replaced ]] && confirm "Put the previous $file back?"; then
        srun cp -a "$BACKUP_DIR$file" "$file"
      elif [[ $put == new ]] && confirm "Remove the new $file again?"; then
        srun rm "$file" # the file this step just created
      fi
      if ((linked)) && confirm "Remove the new link $link again?"; then
        srun rm "$link" # the link this step just created
      fi
      return 0
    fi
  fi

  if cert_in_use "$file"; then
    ok "$file names a certificate that covers $DOMAIN"
    return 0
  fi
  NEED_TLS=1
  addr=$(getent ahosts "$DOMAIN" | awk '{print $1}' | sort -u | paste -sd ' ' || true)
  if [[ -n $addr ]]; then
    info "$DOMAIN resolves to $addr"
  else
    warn "$DOMAIN doesn't resolve yet: add its DNS record before running certbot"
  fi
  cat <<EOF

   ${B}The site is plain HTTP for now.${N} Nobody can sign in until it has HTTPS (LoginProxy's
   cookie needs it), and nobody should try: the password would cross in clear. Once
   $DOMAIN points at this server, get a certificate from Let's Encrypt:

     sudo certbot --nginx -d $DOMAIN --redirect

   certbot adds HTTPS, and the redirect from HTTP, to the block in $file.
   Then, in its HTTPS block, you may add "http2 on;" and Strict-Transport-Security (see
   deploy/nginx/sideband.conf), and: sudo nginx -t && sudo systemctl reload nginx
EOF
}

backups_step() {
  step "8. Backups"
  local t=sideband-backup@$P.timer
  if unit_enabled "$t" && unit_active "$t"; then
    ok "$t is enabled"
  elif confirm "Enable the nightly backup of $P ($t, at about 03:30)?"; then
    srun systemctl enable --now "$t"
  fi
  if confirm "Run a backup now, to see that it works?"; then
    if srun systemctl start "sideband-backup@$P"; then
      sudo_ journalctl -u "sideband-backup@$P" -n 3 --no-pager | indent
    else
      warn "the backup failed: journalctl -u sideband-backup@$P"
    fi
  fi
  info "Backups go to /var/lib/sideband/$P/backups/: include them in the server's off-site backup."
}

cmd_new_service() {
  new_service_args "$@"
  preflight
  new_service_checks
  REALM=$P
  vault_config
  start_vault
  loginproxy_step
  nginx_step
  backups_step
  step "7. Check the chain, from another computer"
  if ((NEED_TLS)); then
    info "${B}First${N}, on this server: sudo certbot --nginx -d $DOMAIN --redirect"
    echo
  fi
  cat <<EOF
   deploy/check-chain https://$DOMAIN

   Then open https://$DOMAIN/, sign in, choose your handle (it is final), publish a post with
   an attachment, copy the cookie __Host-lp-sideband-$P from the developer tools and run:

   deploy/check-chain https://$DOMAIN '__Host-lp-sideband-$P=<value>'

   Accounts for others and agents: docs/DEPLOYMENT.md, "Inviting others" (realm $REALM).
   Before going live: the checklist at the end of docs/DEPLOYMENT.md.
EOF
}

# --- remove-service -------------------------------------------------------------------------

# remove_yaml ENTRIES < LIVE > NEW: removes each "section.key" of ENTRIES (separated by
# spaces) from LIVE: the entry's line and every line indented deeper below it. Comments and
# blank lines that follow it at the entry's level or less are kept, as is everything else.
# Reports on stderr.
remove_yaml() {
  awk -v entries="$1" '
  BEGIN { n = split(entries, e, " "); for (i = 1; i <= n; i++) want[e[i]] = 1 }
  function lead(s) { match(s, /^ */); return RLENGTH }
  {
    line = $0
    blank = (line ~ /^[ \t]*$/)
    comment = (line ~ /^[ \t]*#/)
    if (skipping) {
      if (blank) { held[++nh] = line; next }
      if (lead(line) > ind) { nh = 0; next }
      skipping = 0
      for (j = 1; j <= nh; j++) print held[j]
      nh = 0
    }
    if (!blank && !comment && line ~ /^[^ \t]/) {
      sec = line; sub(/:.*/, "", sec); ind = -1
    } else if (!blank && !comment && sec != "") {
      l = lead(line)
      if (ind < 0) ind = l
      if (l == ind) {
        k = substr(line, l + 1); sub(/:.*/, "", k)
        if ((sec "." k) in want) {
          print "remove " sec "." k > "/dev/stderr"
          done[sec "." k] = 1; skipping = 1; nh = 0; next
        }
      }
    }
    print line
  }
  END {
    for (j = 1; j <= nh; j++) print held[j]
    for (i = 1; i <= n; i++) if (!(e[i] in done)) print "absent " e[i] > "/dev/stderr"
  }'
}

# remove_server_blocks HOST P < SITE > NEW: removes the server blocks whose only server_name is
# HOST (the vault's, and the redirect certbot adds), with the marker comment new-service put
# before them and the blank lines between. Blocks that name HOST among other names are kept
# and reported. Reports on stderr.
remove_server_blocks() {
  awk -v host="$1" -v marker="# Sideband, vault $2 (" '
  function flush_out(   j) { for (j = 1; j <= no; j++) print out[j]; no = 0 }
  function names_only_host(   j, s, m, k, t) {
    m = 0; k = 0
    for (j = 1; j <= nb; j++) {
      s = blk[j]
      if (s !~ /^[ \t]*server_name[ \t]/) continue
      sub(/^[ \t]*server_name[ \t]+/, "", s); sub(/;.*/, "", s)
      t = split(s, nm, /[ \t]+/)
      for (i = 1; i <= t; i++) if (nm[i] != "") { if (nm[i] == host) m++; else k++ }
    }
    if (m > 0 && k > 0) print "kept a server block that also names other hosts: edit it by hand" > "/dev/stderr"
    return m > 0 && k == 0
  }
  function count(s, c,   t) { t = s; return gsub(c, "", t) }
  {
    line = $0; code = line; sub(/#.*/, "", code)
    if (depth == 0 && code ~ /^[ \t]*server[ \t]*\{/) { inblk = 1; nb = 0 }
    if (inblk) {
      blk[++nb] = line
      depth += count(code, "\\{") - count(code, "\\}")
      if (depth == 0) {
        inblk = 0
        if (names_only_host()) {
          while (no > 0 && (out[no] ~ /^[ \t]*$/ || index(out[no], marker) == 1)) no--
          removed++
        } else {
          for (j = 1; j <= nb; j++) out[++no] = blk[j]
        }
      }
      next
    }
    out[++no] = line
  }
  END {
    if (inblk) for (j = 1; j <= nb; j++) out[++no] = blk[j]
    flush_out()
    print "removed " removed + 0 " server block(s) for " host > "/dev/stderr"
  }'
}

remove_service_checks() {
  local u found=0
  for u in "sideband@$P" "sideband-vaultdb@$P" "sideband-backup@$P.timer"; do
    if unit_enabled "$u" || unit_active "$u"; then found=1; fi
  done
  if sudo_ test -e "/etc/sideband/$P.toml" || sudo_ test -e "/etc/sideband/$P.env"; then found=1; fi
  if ((!found)); then
    warn "no units or configuration of the vault $P here; looking for LoginProxy and NGINX entries only"
  fi

  step "Remove the vault $P"
  cat <<EOF
   Taken away (each asked for again):
     NGINX          the server blocks for $DOMAIN in $NGINX_DIR/sites-available/$SITE
     LoginProxy     scope, application and route sideband-$P (and, if you say so, its realm)
     units          sideband@$P, sideband-vaultdb@$P, sideband-backup@$P.timer: stopped, disabled
     configuration  /etc/sideband/$P.toml, /etc/sideband/$P.env: moved to $BACKUP_ROOT/
   Kept, whatever you answer:
     vault          /srv/sideband/$P (the project's knowledge; Obsidian opens it)
     state, backups /var/lib/sideband/$P
     accounts       the realm's database in LoginProxy
EOF
  confirm "Go on? (Each change is asked for again.)" || exit 0
}

last_backup_step() {
  step "Last backup"
  if ! unit_active "sideband@$P" && ! unit_active "sideband-vaultdb@$P"; then
    info "the vault isn't running: no backup now"
    return 0
  fi
  if confirm "Back up the vault and its state now, before taking it down?"; then
    if srun systemctl start "sideband-backup@$P"; then
      sudo_ journalctl -u "sideband-backup@$P" -n 3 --no-pager | indent
    else
      warn "the backup failed: journalctl -u sideband-backup@$P"
      confirm "Go on without it?" || exit 1
    fi
  fi
}

nginx_remove_step() {
  step "NGINX"
  local file=$NGINX_DIR/sites-available/$SITE link=$NGINX_DIR/sites-enabled/$SITE gone=0
  if ! sudo_ test -f "$file"; then
    info "no $file: nothing to remove"
    return 0
  fi
  sudo_ cat "$file" >"$TMP/site-live"
  remove_server_blocks "$DOMAIN" "$P" <"$TMP/site-live" >"$TMP/site-new" 2>"$TMP/site-report"
  indent <"$TMP/site-report"
  if cmp -s "$TMP/site-live" "$TMP/site-new"; then
    ok "$file has no server block for $DOMAIN"
    return 0
  fi

  if ! grep -qE '^[[:space:]]*server[[:space:]]*\{' "$TMP/site-new"; then
    info "No other server block is left in $file."
    if confirm "Remove $file (kept in $BACKUP_ROOT/) and its link in sites-enabled/?"; then
      if sudo_ test -L "$link" && [[ $(sudo_ readlink -f "$link") == "$(sudo_ readlink -f "$file")" ]]; then
        srun rm "$link" # a link to the file being retired
      fi
      backup "$file" move
      gone=1
    fi
  fi
  if ((!gone)); then
    put_file "$TMP/site-new" "$file" 0644 root root
    [[ $PUT == replaced ]] || return 0
  fi

  if srun nginx -t; then
    if confirm "Reload NGINX?"; then srun systemctl reload nginx; fi
  else
    warn "NGINX refuses the configuration; it still runs the previous one"
    if confirm "Put the previous $file back?"; then
      srun cp -a "$BACKUP_DIR$file" "$file"
      if ((gone)) && ! sudo_ test -e "$link"; then srun ln -s "$file" "$link"; fi
    fi
  fi

  if sudo_ test -d "/etc/letsencrypt/live/$DOMAIN"; then
    info "The certificate /etc/letsencrypt/live/$DOMAIN is no longer used; certbot would keep renewing it."
    if have certbot && confirm "Delete it with certbot delete --cert-name $DOMAIN?"; then
      srun certbot delete --cert-name "$DOMAIN" || warn "certbot did not delete it"
    fi
  fi
}

loginproxy_remove_step() {
  step "LoginProxy"
  local cfg=$LOGINPROXY_CONFIG realm entries others
  if ! id loginproxy &>/dev/null || ! sudo_ test -f "$cfg"; then
    warn "LoginProxy isn't installed here (no user loginproxy, or no $cfg): nothing to remove"
    return 0
  fi
  sudo_ cat "$cfg" >"$TMP/lp-live.yaml"
  # The realm is the one this vault's scope names.
  realm=$(loginproxy_index <"$TMP/lp-live.yaml" | awk -v s="sideband-$P" '$1 == "scope" && $2 == s {print $3}')
  [[ $realm != - ]] || realm=''
  entries="session_scopes.sideband-$P applications.sideband-$P routes.sideband-$P"
  if [[ -n $realm ]]; then
    others=$(awk -v r="$realm" '$1 == "realm:" { v = $2; gsub(/["\047]/, "", v); if (v == r) c++ } END { print c + 0 }' "$TMP/lp-live.yaml")
    if ((others > 1)); then
      info "the realm $realm is also used by other session scopes: it stays"
    else
      info "The realm $realm is used by no other scope. Removing it from the configuration keeps its"
      info "database (its accounts) in /var/lib/loginproxy; adding it back later restores them."
      if confirm "Remove the realm $realm from $cfg too?"; then entries="realms.$realm $entries"; fi
    fi
  fi

  remove_yaml "$entries" <"$TMP/lp-live.yaml" >"$TMP/lp-new.yaml" 2>"$TMP/lp-report"
  indent <"$TMP/lp-report"
  if cmp -s "$TMP/lp-live.yaml" "$TMP/lp-new.yaml"; then
    ok "$cfg has no entries of this vault"
    return 0
  fi
  diff -u --label "$cfg" --label "$cfg (new)" "$TMP/lp-live.yaml" "$TMP/lp-new.yaml" | indent || true
  confirm "Remove these entries from $cfg? (It is checked with loginproxy -check first.)" || return 0
  write_loginproxy "$cfg" "$TMP/lp-new.yaml" || return 0
  warn "LoginProxy has no reload: restarting it briefly interrupts every application behind it."
  if confirm "Check the configuration and restart LoginProxy now?"; then
    as_user loginproxy loginproxy -check -config "$cfg" && srun systemctl restart loginproxy
  else
    info "Until LoginProxy restarts it keeps routing $DOMAIN to the vault's socket."
  fi
  info "Access tokens issued for sideband-$P stop working; revoke them to tidy up: loginproxyctl token list"
}

units_remove_step() {
  step "Units"
  local u
  for u in "sideband-backup@$P.timer" "sideband@$P" "sideband-vaultdb@$P"; do
    if unit_enabled "$u" || unit_active "$u"; then
      if confirm "Stop and disable $u?"; then srun systemctl disable --now "$u"; fi
    else
      ok "$u is neither running nor enabled"
    fi
  done
  systemctl reset-failed "sideband@$P" "sideband-vaultdb@$P" "sideband-backup@$P" 2>/dev/null || true
}

config_remove_step() {
  step "Configuration"
  local f
  for f in "/etc/sideband/$P.toml" "/etc/sideband/$P.env"; do
    if ! sudo_ test -e "$f"; then
      ok "no $f"
    elif unit_active "sideband@$P" || unit_active "sideband-vaultdb@$P"; then
      warn "the vault still runs: $f stays"
    elif confirm "Move $f to $BACKUP_ROOT/? (Its VaultDB port becomes free.)"; then
      backup "$f" move
    fi
  done
}

cmd_remove_service() {
  (($# == 1)) || usage
  parse_host "$1"
  preflight
  remove_service_checks
  last_backup_step
  nginx_remove_step
  loginproxy_remove_step
  units_remove_step
  config_remove_step
  step "Done"
  cat <<EOF
   Kept: the vault /srv/sideband/$P and /var/lib/sideband/$P (state and backups).
   Keep them as long as the project's knowledge matters. To serve the vault again:
     ./quickstart.sh new-service $DOMAIN PORT
EOF
}

# --- list-services --------------------------------------------------------------------------

# loginproxy_index < CONFIG: one line per session scope ("scope NAME REALM"), application
# ("app NAME") and route ("route NAME UPSTREAM") of LoginProxy's configuration.
loginproxy_index() {
  awk '
  function unq(s) { gsub(/^["\047]|["\047]$/, "", s); return s }
  /^[^ \t#]/ { sec = $0; sub(/:.*/, "", sec); ind = ""; cur = ""; next }
  (sec == "session_scopes" || sec == "routes" || sec == "applications") && /^[ \t]+[^ \t#]/ {
    match($0, /^ */); l = RLENGTH; if (ind == "") ind = l
    if (l == ind) {
      cur = substr($0, l + 1); sub(/[ \t]*:.*/, "", cur); cur = unq(cur)
      if (sec == "routes") up[cur] = "-"; else if (sec == "applications") app[cur] = 1; else realm[cur] = "-"
      next
    }
    if (sec == "session_scopes" && $1 == "realm:") realm[cur] = unq($2)
    if (sec == "routes" && $1 == "upstream:") up[cur] = unq($2)
  }
  END {
    for (s in realm) print "scope", s, realm[s]
    for (r in up) print "route", r, up[r]
    for (a in app) print "app", a
  }'
}

# nginx_index < CONFIG: one line per server name of each server block that sets an
# X-Gateway-Route: "ROUTE HOST https|http CERT" (https if the block listens with ssl or names
# a certificate; CERT is its ssl_certificate, or -).
nginx_index() {
  awk '
  function count(s, c,   t) { t = s; return gsub(c, "", t) }
  {
    code = $0; sub(/#.*/, "", code)
    if (depth == 0 && code ~ /^[ \t]*server[ \t]*\{/) { inblk = 1; names = ""; route = ""; tls = "http"; cert = "-" }
    if (inblk) {
      if (code ~ /^[ \t]*server_name[ \t]/) { s = code; sub(/^[ \t]*server_name[ \t]+/, "", s); sub(/;.*/, "", s); names = s }
      if (code ~ /X-Gateway-Route[ \t]/) { s = code; sub(/.*X-Gateway-Route[ \t]+/, "", s); sub(/;.*/, "", s); route = s }
      if (code ~ /^[ \t]*listen[ \t][^;]*ssl/ || code ~ /^[ \t]*ssl_certificate[ \t]/) tls = "https"
      if (code ~ /^[ \t]*ssl_certificate[ \t]/) { s = code; sub(/^[ \t]*ssl_certificate[ \t]+/, "", s); sub(/[ \t]*;.*/, "", s); cert = s }
      depth += count(code, "\\{") - count(code, "\\}")
      if (depth == 0) {
        inblk = 0
        if (route != "") { n = split(names, nm, /[ \t]+/); for (i = 1; i <= n; i++) if (nm[i] != "") print route, nm[i], tls, cert }
      }
    }
  }'
}

cmd_list_services() {
  (($# == 0)) || usage
  preflight
  local names p host port tls realm route vd sb timer last f
  local -a notes
  local lp=$TMP/lp-index ng=$TMP/nginx-index
  : >"$lp"
  : >"$ng"
  if sudo_ test -f "$LOGINPROXY_CONFIG"; then sudo_ cat "$LOGINPROXY_CONFIG" | loginproxy_index >"$lp"; fi
  mapfile -t f < <(sudo_ find "$NGINX_DIR/sites-available" "$NGINX_DIR/conf.d" -maxdepth 1 -type f 2>/dev/null)
  if ((${#f[@]})); then sudo_ cat "${f[@]}" | nginx_index >"$ng"; fi

  # Every vault any part of the arrangement knows of: a leftover shows up too.
  names=$(
    {
      sudo_ find /etc/sideband -maxdepth 1 \( -name '*.toml' -o -name '*.env' \) -printf '%f\n' 2>/dev/null |
        sed 's/\.[a-z]*$//'
      sudo_ find /srv/sideband -mindepth 1 -maxdepth 1 -type d -printf '%f\n' 2>/dev/null
      systemctl list-units --all --plain --no-legend 'sideband@*' 'sideband-vaultdb@*' 2>/dev/null |
        awk '{print $1}' | sed -n 's/^sideband\(-vaultdb\)\{0,1\}@\(.*\)\.service$/\2/p'
      awk '$1 == "route" && $2 ~ /^sideband-/ {print substr($2, 10)}' "$lp"
      awk '$1 ~ /^sideband-/ {print substr($1, 10)}' "$ng"
    } | sort -u
  )
  if [[ -z $names ]]; then
    info "no vaults here. Add one with ./quickstart.sh new-service HOST PORT"
    return 0
  fi

  printf '\n%s%-14s %-40s %-5s %-6s %-9s %-9s %-17s %s%s\n' "$B" \
    VAULT HOST PORT TLS VAULTDB SIDEBAND "LAST BACKUP" REALM "$N"
  local -a problems=() retired=()
  for p in $names; do
    notes=()
    host=$(awk -v r="sideband-$p" '$1 == r {print $2}' "$ng" | sort -u | paste -sd, -)
    tls=$(awk -v r="sideband-$p" '$1 == r {print $3}' "$ng" | sort -u | tail -n1)
    port=$(sudo_ sed -n 's/^VAULTDB_PORT=//p' "/etc/sideband/$p.env" 2>/dev/null || true)
    realm=$(awk -v s="sideband-$p" '$1 == "scope" && $2 == s {print $3}' "$lp")
    route=$(awk -v r="sideband-$p" '$1 == "route" && $2 == r {print $3}' "$lp")
    vd=$(systemctl is-active "sideband-vaultdb@$p" 2>/dev/null || true)
    sb=$(systemctl is-active "sideband@$p" 2>/dev/null || true)
    if unit_enabled "sideband-backup@$p.timer"; then timer=on; else timer=off; fi
    last=$(sudo_ find "/var/lib/sideband/$p/backups" -mindepth 1 -maxdepth 1 -type d -name '*Z' \
      -printf '%f\n' 2>/dev/null | sort | tail -n1 || true)
    if [[ -n $last ]]; then
      last="${last:0:4}-${last:4:2}-${last:6:2} ${last:9:2}:${last:11:2}Z"
    else
      last=none
    fi

    if ! sudo_ test -f "/etc/sideband/$p.toml" && ! sudo_ test -f "/etc/sideband/$p.env" &&
      [[ $vd != active && $sb != active && -z $host && -z $route ]]; then
      if sudo_ test -d "/srv/sideband/$p"; then retired+=("$p"); fi
    else
      sudo_ test -f "/etc/sideband/$p.toml" || notes+=("no /etc/sideband/$p.toml")
      [[ -n $port ]] || notes+=("no VaultDB port (/etc/sideband/$p.env)")
      sudo_ test -d "/srv/sideband/$p" || notes+=("no vault folder /srv/sideband/$p")
      [[ $vd == active ]] || notes+=("sideband-vaultdb@$p is $vd")
      [[ $sb == active ]] || notes+=("sideband@$p is $sb")
      if [[ $sb == active ]] && ! sudo_ test -S "/run/sideband/$p/http.sock"; then
        notes+=("no socket /run/sideband/$p/http.sock")
      fi
      [[ $timer == on ]] || notes+=("backup timer is off")
      if [[ -z $route ]]; then
        notes+=("no LoginProxy route sideband-$p")
      elif [[ $route != "unix:/run/sideband/$p/http.sock" ]]; then
        notes+=("LoginProxy route sideband-$p goes to $route")
      fi
      [[ -n $realm ]] || notes+=("no LoginProxy session scope sideband-$p")
      if [[ -z $host ]]; then
        notes+=("no NGINX server block with route sideband-$p")
      elif [[ $tls != https ]]; then
        notes+=("plain HTTP: sudo certbot --nginx -d ${host%%,*} --redirect")
      fi
    fi
    printf '%-14s %-40s %-5s %-6s %-9s %-9s %-17s %s\n' "$p" "${host:--}" "${port:--}" "${tls:--}" \
      "${vd:--}" "${sb:--}" "$last" "${realm:--}"
    if ((${#notes[@]})); then problems+=("$p:" "${notes[@]/#/  }"); fi
  done
  echo
  if ((${#retired[@]})); then
    info "retired (only the vault and its state are kept): ${retired[*]}"
  fi
  if ((${#problems[@]})); then
    printf '   %snot complete or not running:%s\n' "$YEL" "$N"
    printf '     %s\n' "${problems[@]}"
  else
    ok "every vault in service is complete and running"
  fi
}

# --- status-service -------------------------------------------------------------------------

PROBLEMS=0
good() { ok "$*"; }
bad() {
  warn "$*"
  PROBLEMS=$((PROBLEMS + 1))
}

# expect PATH MODE OWNER GROUP: is PATH there, with that mode and owner?
expect() {
  local have
  if ! have=$(sudo_ stat -c '%a %U %G' "$1" 2>/dev/null); then
    bad "$1 is missing"
    return 1
  fi
  if [[ $have == "${2#0} $3 $4" ]]; then
    good "$1 ($have)"
  else
    bad "$1 is $have; it should be ${2#0} $3 $4"
  fi
}

# unit_status UNIT: state, enablement, since when and restarts, from systemctl show.
unit_status() {
  local u=$1 k v active='' sub='' file='' since='' restarts='' result=''
  while IFS='=' read -r k v; do
    case $k in
    ActiveState) active=$v ;;
    SubState) sub=$v ;;
    UnitFileState) file=$v ;;
    ActiveEnterTimestamp) since=$v ;;
    NRestarts) restarts=$v ;;
    Result) result=$v ;;
    esac
  done < <(systemctl show -p ActiveState -p SubState -p UnitFileState -p ActiveEnterTimestamp \
    -p NRestarts -p Result "$u" 2>/dev/null)
  if [[ $active == active ]]; then
    good "$u is $active ($sub) since ${since:-?}${restarts:+, $restarts restart(s)}"
  else
    bad "$u is ${active:-unknown}${result:+ (result: $result)}: journalctl -u $u"
  fi
  [[ $file == enabled ]] || bad "$u is ${file:-not enabled}: it won't start at boot (systemctl enable $u)"
}

status_config() {
  step "Configuration"
  local toml=/etc/sideband/$P.toml env=/etc/sideband/$P.env tp channels
  expect "$toml" 0640 root sideband || true
  expect "$env" 0640 root sideband || true
  PORT=$(sudo_ sed -n 's/^VAULTDB_PORT=//p' "$env" 2>/dev/null || true)
  tp=$(sudo_ sed -n 's/^url *= *"http:\/\/127\.0\.0\.1:\([0-9]*\).*/\1/p' "$toml" 2>/dev/null || true)
  if [[ -n $PORT && $PORT == "$tp" ]]; then
    good "VaultDB port $PORT, the same in both"
  elif [[ -n $PORT || -n $tp ]]; then
    bad "VaultDB port ${PORT:-?} in $env, ${tp:-?} in $toml: they must match"
  fi
  if sudo_ grep -q '^[[:space:]]*\[dev\]' "$toml" 2>/dev/null; then
    bad "$toml has a [dev] section: anyone reaching it acts as one user without signing in"
  fi
  channels=$(sudo_ sed -n 's/^channels *= *//p' "$toml" 2>/dev/null || true)
  [[ -z $channels ]] || info "channels created at start: $channels"
}

status_vault() {
  step "Vault"
  local v=/srv/sideband/$P size n
  expect "$v" 0700 sideband sideband || return 0
  expect "$v/.vaultdb/server.token" 0600 sideband sideband || true
  size=$(sudo_ du -sh --exclude=.vaultdb "$v" 2>/dev/null | cut -f1 || true)
  n=$(sudo_ find "$v/Channels" -mindepth 1 -maxdepth 1 -type d 2>/dev/null | wc -l || true)
  info "${size:-?} without .vaultdb/, $n channel(s)"
  size=$(sudo_ du -sh "/var/lib/sideband/$P/state.sqlite" 2>/dev/null | cut -f1 || true)
  if [[ -n $size ]]; then info "Sideband's state: /var/lib/sideband/$P/state.sqlite, $size"; fi
}

status_services() {
  step "Services"
  local sock=/run/sideband/$P/http.sock listen code out
  unit_status "sideband-vaultdb@$P"
  if [[ -n $PORT ]]; then
    listen=$(ss -Hltn "sport = :$PORT" 2>/dev/null | awk '{print $4}' | paste -sd ' ' || true)
    if [[ -z $listen ]]; then
      bad "nothing listens on port $PORT"
    elif [[ $listen =~ ^((127\.0\.0\.1|\[::1\]):[0-9]+[[:space:]]*)+$ ]]; then
      good "VaultDB listens on $listen, loopback only"
    else
      bad "port $PORT is open on $listen: VaultDB must listen on loopback only"
    fi
  fi
  unit_status "sideband@$P"
  if expect "$sock" 0660 sideband sideband; then
    expect "/run/sideband/$P" 0750 sideband sideband || true
    if have curl; then
      code=$(sudo_ curl -s -o /dev/null -w '%{http_code}' --max-time 5 --unix-socket "$sock" \
        http://localhost/api/me || true)
      if [[ $code == 401 ]]; then
        good "Sideband answers on its socket (anonymous /api/me: 401)"
      else
        bad "Sideband's socket answered ${code:-nothing} to an anonymous /api/me, not 401"
      fi
    fi
  fi
  if out=$(sudo -u sideband -- /usr/local/bin/sideband check --config "/etc/sideband/$P.toml" 2>&1); then
    good "sideband check: ${out//$'\n'/ }"
  else
    bad "sideband check failed: ${out//$'\n'/ }"
  fi
}

status_loginproxy() {
  step "LoginProxy"
  local cfg=$LOGINPROXY_CONFIG idx=$TMP/lp-index realm upstream counts
  if ! id loginproxy &>/dev/null || ! sudo_ test -f "$cfg"; then
    bad "LoginProxy isn't installed here (no user loginproxy, or no $cfg)"
    return 0
  fi
  if unit_active loginproxy; then good "loginproxy is active"; else bad "loginproxy is not running"; fi
  if id -nG loginproxy | tr ' ' '\n' | grep -qx sideband; then
    if loginproxy_lacks_group; then
      bad "loginproxy joined the group sideband after it started: restart it to reach the socket"
    else
      good "loginproxy is in the group sideband"
    fi
  else
    bad "loginproxy is not in the group sideband: it can't reach the socket (usermod -aG sideband loginproxy)"
  fi
  sudo_ cat "$cfg" | loginproxy_index >"$idx"
  REALM=$(awk -v s="sideband-$P" '$1 == "scope" && $2 == s {print $3}' "$idx")
  upstream=$(awk -v r="sideband-$P" '$1 == "route" && $2 == r {print $3}' "$idx")
  if [[ -n $REALM && $REALM != - ]]; then
    good "session scope sideband-$P, realm $REALM (cookie __Host-lp-sideband-$P)"
  else
    bad "no session scope sideband-$P (with a realm) in $cfg"
  fi
  if grep -qx "app sideband-$P" "$idx"; then
    good "application sideband-$P"
  else
    bad "no application sideband-$P in $cfg"
  fi
  if [[ $upstream == "unix:/run/sideband/$P/http.sock" ]]; then
    good "route sideband-$P to $upstream"
  elif [[ -n $upstream ]]; then
    bad "route sideband-$P goes to $upstream, not unix:/run/sideband/$P/http.sock"
  else
    bad "no route sideband-$P in $cfg"
  fi
  realm=$REALM
  if [[ -n $realm && $realm != - ]] && unit_active loginproxy; then
    counts=$(sudo -u loginproxy -- loginproxyctl realm list 2>/dev/null |
      awk -v r="$realm" '$1 == r {print $2 " account(s), " $3 " active"}' || true)
    if [[ -n $counts ]]; then info "realm $realm: $counts"; else bad "LoginProxy doesn't list the realm $realm"; fi
  fi
}

# loginproxy_listen < CONFIG: LoginProxy's server.listen ("unix:/path" or "host:port").
loginproxy_listen() {
  awk '
  /^[^ \t#]/ { sec = $0; sub(/:.*/, "", sec); next }
  sec == "server" && $1 == "listen:" { v = $2; gsub(/^["\047]|["\047]$/, "", v); print v; exit }'
}

# nginx_upstream NAME < NGINX'S CONFIGURATION (nginx -T): the servers of upstream NAME.
nginx_upstream() {
  awk -v name="$1" '
  { code = $0; sub(/#.*/, "", code) }
  !inup && code ~ ("^[ \t]*upstream[ \t]+" name "[ \t]*[{]") { inup = 1; next }
  inup && code ~ /[}]/ { inup = 0; next }
  inup && code ~ /^[ \t]*server[ \t]/ { s = code; sub(/^[ \t]*server[ \t]+/, "", s); sub(/[ \t;].*/, "", s); print s }'
}

# group_ids PID: the supplementary group ids of a process.
group_ids() { sed -n 's/^Groups:[[:space:]]*//p' "/proc/$1/status" 2>/dev/null | tr -s ' \t' '\n'; }

# Does NGINX send requests where LoginProxy listens, and can it open LoginProxy's socket?
status_upstream() {
  local conf=$TMP/nginx-T name listen target ok_target=0 dir gid group wuser pid
  local -a targets
  if ! sudo_ nginx -T >"$conf" 2>/dev/null; then
    bad "nginx -T fails: can't see which upstream NGINX sends requests to"
    return 0
  fi
  # The upstream that LoginProxy's snippet proxies to (proxy_pass http://NAME;).
  name=$(sed -n 's/^[[:space:]]*proxy_pass[[:space:]]\{1,\}https\{0,1\}:\/\/\([A-Za-z0-9_.-]*\)[[:space:]]*;.*/\1/p' \
    "$NGINX_DIR/snippets/loginproxy-common.conf" 2>/dev/null | head -n1)
  name=${name:-loginproxy}
  mapfile -t targets < <(nginx_upstream "$name" <"$conf")
  if ((${#targets[@]} == 0)); then
    bad "NGINX has no 'upstream $name' (LoginProxy's deploy/nginx/loginproxy.conf defines it)"
    return 0
  fi
  if ! sudo_ test -f "$LOGINPROXY_CONFIG"; then
    info "NGINX's upstream $name: ${targets[*]} (no $LOGINPROXY_CONFIG to compare with)"
    return 0
  fi
  listen=$(sudo_ cat "$LOGINPROXY_CONFIG" | loginproxy_listen)
  if [[ -z $listen ]]; then
    bad "no server.listen in $LOGINPROXY_CONFIG"
    return 0
  fi
  for target in "${targets[@]}"; do
    if [[ $target == "$listen" ]]; then
      ok_target=1
    elif [[ $listen != unix:* && $target != unix:* && ${target##*:} == "${listen##*:}" &&
      ${listen%:*} =~ ^(|0\.0\.0\.0|\[::\])$ ]]; then
      ok_target=1 # LoginProxy listens on every address, so on this one too
    else
      bad "NGINX's upstream $name sends to $target, but LoginProxy listens on $listen: every request is a 502"
    fi
  done
  ((ok_target)) || return 0
  if [[ ${targets[*]} == "$listen" ]]; then
    good "NGINX's upstream $name sends to $listen, where LoginProxy listens"
  else
    good "NGINX's upstream $name sends to ${targets[*]}; LoginProxy listens on $listen"
  fi

  if [[ $listen != unix:* ]]; then
    if [[ ${listen%:*} =~ ^(|0\.0\.0\.0|\[::\])$ ]]; then
      info "LoginProxy listens on every address: only its trusted_ingress keeps other machines out"
    fi
    info "LoginProxy listens on TCP: any local user can connect to it; a socket is safer (DEPLOYMENT.md)"
    return 0
  fi
  if ! sudo_ test -S "${listen#unix:}"; then
    bad "LoginProxy's socket ${listen#unix:} doesn't exist: is LoginProxy running with this configuration?"
    return 0
  fi
  # The workers open the socket: they need the group of its folder (and of the socket).
  dir=$(dirname "${listen#unix:}")
  gid=$(sudo_ stat -c '%g' "$dir")
  group=$(getent group "$gid" | cut -d: -f1)
  wuser=$(sed -n 's/^[[:space:]]*user[[:space:]]\{1,\}\([^[:space:];]*\).*/\1/p' "$conf" | head -n1)
  wuser=${wuser:-www-data}
  if ! id -nG "$wuser" 2>/dev/null | tr ' ' '\n' | grep -qx "${group:-$gid}"; then
    bad "NGINX's user $wuser isn't in the group ${group:-$gid} of $dir: sudo usermod -aG ${group:-$gid} $wuser, then reload NGINX"
    return 0
  fi
  pid=$(pgrep -u "$wuser" -f 'nginx: worker process' | head -n1 || true)
  if [[ -n $pid ]] && ! group_ids "$pid" | grep -qx "$gid"; then
    bad "NGINX's workers started before $wuser joined the group ${group:-$gid}: reload NGINX"
  else
    good "NGINX's workers ($wuser) can open ${listen#unix:} (group ${group:-$gid})"
  fi
}

status_nginx() {
  step "NGINX"
  local -a files
  local f route host tls cert found=0 end days enabled
  if ! have nginx; then
    bad "NGINX isn't installed"
    return 0
  fi
  if unit_active nginx; then good "nginx is active"; else bad "nginx is not running"; fi
  if sudo_ nginx -t -q 2>/dev/null; then good "nginx -t passes"; else bad "nginx -t fails: run sudo nginx -t"; fi
  status_upstream
  mapfile -t files < <(sudo_ find "$NGINX_DIR/sites-available" "$NGINX_DIR/conf.d" -maxdepth 1 -type f 2>/dev/null)
  TLS=http
  for f in "${files[@]}"; do
    while read -r route host tls cert; do
      [[ $host == "$DOMAIN" ]] || continue
      found=1
      if [[ $route == "sideband-$P" ]]; then
        good "$f: a server block ($tls) routes $DOMAIN to sideband-$P"
      else
        bad "$f: a server block routes $DOMAIN to $route, not sideband-$P"
      fi
      [[ $tls == https ]] && TLS=https
      if [[ $cert != - ]]; then
        if ! end=$(sudo_ openssl x509 -in "$cert" -noout -enddate 2>/dev/null); then
          bad "certificate $cert can't be read"
        else
          end=${end#notAfter=}
          days=$((($(date -d "$end" +%s) - $(date +%s)) / 86400))
          if ! sudo_ openssl x509 -in "$cert" -noout -checkhost "$DOMAIN" 2>/dev/null | grep -q 'does match'; then
            bad "certificate $cert doesn't cover $DOMAIN"
          elif ((days < 20)); then
            bad "certificate $cert expires in $days day(s) ($end): is certbot's renewal timer running?"
          else
            good "certificate $cert, valid for $days more days"
          fi
        fi
      fi
    done < <(sudo_ cat "$f" | nginx_index)
    if ((found)); then
      if [[ $f == "$NGINX_DIR"/sites-available/* ]]; then
        enabled=$NGINX_DIR/sites-enabled/$(basename "$f")
        if sudo_ test -e "$enabled"; then good "$enabled is enabled"; else bad "$f is not enabled (no $enabled)"; fi
      fi
      break
    fi
  done
  if ((!found)); then
    bad "no server block for $DOMAIN with an X-Gateway-Route in $NGINX_DIR"
    TLS=''
  elif [[ $TLS != https ]]; then
    bad "plain HTTP: nobody can sign in. Run: sudo certbot --nginx -d $DOMAIN --redirect"
  fi
}

status_site() {
  step "Through the site, from this server"
  local base code
  if ! have curl; then
    info "curl isn't installed: skipped"
    return 0
  fi
  [[ -n $TLS ]] || {
    info "no server block: skipped"
    return 0
  }
  base=$TLS://$DOMAIN
  # LoginProxy sends an anonymous GET or HEAD to the sign-in page and answers 401 to anything
  # else (its docs/PROTOCOL.md): either way, the request doesn't reach Sideband.
  local where
  read -r code where < <(curl -s -o /dev/null -w '%{http_code} %{redirect_url}\n' --max-time 10 \
    "$base/api/me" || true)
  if [[ $code == 302 && $where == "$base/login?next="* ]]; then
    good "an anonymous GET $base/api/me is sent to the sign-in page (302): it stops at LoginProxy"
  else
    bad "an anonymous GET $base/api/me is ${code:-unreachable}${where:+ to $where}, expected 302 to $base/login?next=…"
  fi
  code=$(curl -s -o /dev/null -w '%{http_code}' --max-time 10 -X POST "$base/api/me/handle" || true)
  if [[ $code == 401 ]]; then
    good "an anonymous POST $base/api/me/handle is 401: it stops at LoginProxy"
  else
    bad "an anonymous POST $base/api/me/handle is ${code:-unreachable}, expected 401"
  fi
  code=$(curl -s -o /dev/null -w '%{http_code}' --max-time 10 "$base/login" || true)
  if [[ $code == 200 ]]; then good "$base/login is served"; else bad "$base/login is ${code:-unreachable}, expected 200"; fi
  if [[ $TLS == https ]]; then
    code=$(curl -s -o /dev/null -w '%{http_code}' --max-time 10 "http://$DOMAIN/login" || true)
    case $code in
    301 | 302 | 307 | 308) good "http://$DOMAIN redirects to HTTPS ($code)" ;;
    *) bad "http://$DOMAIN/login is ${code:-unreachable}, expected a redirect to HTTPS" ;;
    esac
  fi
  info "The full check, signed in too: deploy/check-chain $base, from another computer"
}

status_backups() {
  step "Backups"
  local t=sideband-backup@$P.timer next result dirs d stamp age size
  if unit_enabled "$t" && unit_active "$t"; then
    next=$(systemctl show -p NextElapseUSecRealtime --value "$t" 2>/dev/null || true)
    good "$t is enabled${next:+; next run $next}"
  else
    bad "$t is not enabled: no nightly backups (systemctl enable --now $t)"
  fi
  result=$(systemctl show -p Result --value "sideband-backup@$P.service" 2>/dev/null || true)
  if [[ -n $result && $result != success ]]; then
    bad "the last backup run ended with '$result': journalctl -u sideband-backup@$P"
  fi
  mapfile -t dirs < <(sudo_ find "/var/lib/sideband/$P/backups" -mindepth 1 -maxdepth 1 -type d -name '*Z' \
    -printf '%f\n' 2>/dev/null | sort -r | head -n 3)
  if ((${#dirs[@]} == 0)); then
    bad "no backups yet in /var/lib/sideband/$P/backups"
    return 0
  fi
  for d in "${dirs[@]}"; do
    size=$(sudo_ du -sh "/var/lib/sideband/$P/backups/$d" 2>/dev/null | cut -f1 || true)
    info "$d  ${size:-?}"
  done
  stamp=${dirs[0]}
  stamp="${stamp:0:4}-${stamp:4:2}-${stamp:6:2} ${stamp:9:2}:${stamp:11:2}:${stamp:13:2} UTC"
  age=$((($(date +%s) - $(date -d "$stamp" +%s)) / 3600))
  if ((age > 36)); then
    bad "the newest backup is $age hours old"
  else
    good "the newest backup is $age hour(s) old; copy /var/lib/sideband/$P/backups/ off the server"
  fi
}

status_log() {
  step "Warnings and errors in the last 24 hours"
  local log
  log=$(sudo_ journalctl -u "sideband@$P" -u "sideband-vaultdb@$P" -u "sideband-backup@$P" \
    -p warning --since '24 hours ago' --no-pager -q 2>/dev/null || true)
  if [[ -z $log ]]; then
    good "none"
  else
    info "$(wc -l <<<"$log") line(s); the last ones:"
    tail -n 10 <<<"$log" | indent
  fi
}

cmd_status_service() {
  (($# == 1)) || usage
  parse_host "$1"
  preflight
  step "Vault $P at $DOMAIN"
  status_config
  status_vault
  status_services
  status_loginproxy
  status_nginx
  status_site
  status_backups
  status_log
  echo
  if ((PROBLEMS == 0)); then
    ok "no problems found"
  else
    printf '   %s%d problem(s) found%s: see the warnings above\n' "$YEL" "$PROBLEMS" "$N"
    exit 1
  fi
}

# --- list-users -----------------------------------------------------------------------------

# toml_admins < TOML: the entries of `admins` in [server], one per line. The array may span
# lines; comments don't count.
toml_admins() {
  awk '
  { sub(/#.*/, "") }
  !inarr && /^[ \t]*\[/ { sec = $0; gsub(/[ \t]/, "", sec); next }
  !inarr && sec == "[server]" && /^[ \t]*admins[ \t]*=/ { inarr = 1; sub(/^[^=]*=/, "") }
  inarr {
    while (match($0, /"[^"]*"|\047[^\047]*\047|\]/)) {
      t = substr($0, RSTART, RLENGTH); $0 = substr($0, RSTART + RLENGTH)
      if (t == "]") { inarr = 0; break }
      print substr(t, 2, length(t) - 2)
    }
  }'
}

# Prints "FILE|TYPE|HANDLE|KIND|JOINED|UUID" for each profile given, from its frontmatter.
# Anyone who edits the vault can write these: control characters and | become ?.
# shellcheck disable=SC2016 # awk's $, not the shell's
PROFILE_AWK='
function clean(s) { gsub(/[^ -~]|[|]/, "?", s); return s }
function flush() {
  if (file != "") print clean(file) "|" v["type"] "|" v["handle"] "|" v["kind"] "|" v["joined"] "|" v["user_id"]
  split("", v)
}
FNR == 1 { flush(); file = FILENAME; sub(/.*\//, "", file); sub(/\.md$/, "", file); fm = 0 }
{ sub(/\r$/, "") }
FNR == 1 && /^---[ \t]*$/ { fm = 1; next }
fm && /^---[ \t]*$/ { fm = 0 }
fm && /^(type|handle|kind|joined|user_id):/ {
  k = $0; sub(/:.*/, "", k)
  x = $0; sub(/^[^:]*:[ \t]*/, "", x); sub(/[ \t]+$/, "", x); gsub(/^["\047]|["\047]$/, "", x)
  v[k] = clean(x)
}
END { flush() }'

UUID_RE='^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$'

# print_users PROFILES ADMINS: the table, then what is wrong, from files holding what
# PROFILE_AWK and toml_admins print.
print_users() {
  local file type handle kind joined uuid a mark n=0
  local -a problems=()
  local -A admins=() kinds=() names=()
  while IFS= read -r a; do
    a=${a,,}
    if [[ $a =~ $UUID_RE ]]; then
      admins[$a]=1
    else
      problems+=("admins: '${a//[^[:print:]]/?}' is not a UUID: Sideband won't start with it")
    fi
  done <"$2"
  printf '\n%s%-32s %-8s %-6s %-11s %s%s\n' "$B" HANDLE KIND ADMIN JOINED UUID "$N"
  while IFS='|' read -r file type handle kind joined uuid; do
    [[ $type == sideband-participant ]] || continue
    uuid=${uuid,,}
    if [[ $handle != "$file" || ! $uuid =~ $UUID_RE ]]; then
      problems+=("Participants/$file.md: its handle or user_id is wrong: Sideband ignores it")
      continue
    fi
    kind=${kind:-person}
    kinds[$uuid]=$kind
    names[$uuid]=$handle
    mark=-
    if [[ -n ${admins[$uuid]:-} && $kind == person ]]; then mark=yes; fi
    printf '%-32s %-8s %-6s %-11s %s\n' "$handle" "$kind" "$mark" "${joined:0:10}" "$uuid"
    n=$((n + 1))
  done < <(LC_ALL=C sort "$1")
  echo
  for a in "${!admins[@]}"; do
    if [[ -z ${kinds[$a]:-} ]]; then
      problems+=("admins: $a is nobody who has joined this vault")
    elif [[ ${kinds[$a]} != person ]]; then
      problems+=("admins: $a is ${names[$a]}, an agent or service: it gains nothing")
    fi
  done
  info "$n participant(s)"
  for a in "${problems[@]}"; do warn "$a"; done
}

# stale_since UNIT FILE...: the files changed after UNIT last started, so it doesn't use them yet.
stale_since() {
  local since f at
  since=$(systemctl show -p ActiveEnterTimestamp "$1" 2>/dev/null | sed 's/^[^=]*=//')
  [[ -n $since ]] && since=$(LC_ALL=C date -d "$since" +%s 2>/dev/null) || return 0
  shift
  for f in "$@"; do
    at=$(sudo_ stat -c %Y "$f" 2>/dev/null) || continue
    if ((at > since)); then printf '%s\n' "$f"; fi
  done
}

cmd_list_users() {
  (($# == 1)) || usage
  parse_host "$1"
  preflight
  local toml=/etc/sideband/$P.toml dir=/srv/sideband/$P/Participants stale
  sudo_ test -d "/srv/sideband/$P" || die "there is no vault /srv/sideband/$P (./quickstart.sh list-services)"
  : >"$TMP/profiles"
  : >"$TMP/admins"
  if sudo_ test -d "$dir"; then
    sudo_ find "$dir" -maxdepth 1 -type f -name '*.md' -exec awk "$PROFILE_AWK" {} + >"$TMP/profiles"
  fi
  if sudo_ test -f "$toml"; then
    sudo_ cat "$toml" | toml_admins >"$TMP/admins"
  else
    warn "no $toml: can't tell who is an administrator"
  fi
  print_users "$TMP/profiles" "$TMP/admins"
  if unit_active "sideband@$P"; then
    stale=$(stale_since "sideband@$P" "$toml" /usr/local/bin/sideband | paste -sd ' ')
    [[ -z $stale ]] ||
      warn "changed since Sideband started, so not in effect yet: $stale. sudo systemctl restart sideband@$P"
  else
    warn "sideband@$P isn't running"
  fi
  info "Accounts that haven't chosen a handle yet aren't here: sudo -u loginproxy loginproxyctl user list --realm REALM"
}

main() {
  case ${1:-} in
  install)
    shift
    while (($#)); do
      case $1 in
      -y | --yes) YES=1 ;;
      *) usage ;;
      esac
      shift
    done
    cmd_install
    ;;
  new-service)
    shift
    cmd_new_service "$@"
    ;;
  remove-service)
    shift
    cmd_remove_service "$@"
    ;;
  list-services)
    shift
    cmd_list_services "$@"
    ;;
  status-service)
    shift
    cmd_status_service "$@"
    ;;
  list-users)
    shift
    cmd_list_users "$@"
    ;;
  -h | --help | help) usage 0 ;;
  *) usage ;;
  esac
}

if [[ ${BASH_SOURCE[0]} == "$0" ]]; then
  main "$@"
fi
