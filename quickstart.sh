#!/usr/bin/env bash
# Sideband quick start: the steps of docs/DEPLOYMENT.md as one script.
#
#   ./quickstart.sh install                 build Sideband, VaultDB and the web client, then
#                                           install programs, folders and unit templates (steps 1-2)
#   ./quickstart.sh new-service HOST PORT   add a vault served at https://HOST, with VaultDB on
#                                           127.0.0.1:PORT (steps 3-8). The project name is HOST's
#                                           first label: deimpacto.sideband.example.com -> deimpacto
#
# Run it from the Sideband checkout as your own user: it uses sudo where root is needed. It
# asks before every change, shows the difference before replacing a file, and keeps what it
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

# confirm QUESTION: yes or no from the terminal; anything but yes is no.
confirm() {
  local a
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
  if confirm "Set $p to mode $2, owner $3:$4? (Say no if you changed it on purpose, e.g. for isolated vaults.)"; then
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
}

web_client() {
  step "Web client"
  local src=$ROOT/web/dist dest=/usr/local/share/sideband/web
  ensure_dir /usr/local/share/sideband 0755 root root
  if sudo_ test -e "$dest"; then
    if sudo_ diff -rq "$src" "$dest" >/dev/null 2>&1; then
      ok "$dest is up to date"
      return 0
    fi
    info "$dest differs from $src:"
    { sudo_ diff -rq "$src" "$dest" || true; } | head -n 20 | indent
    confirm "Replace the web client in $dest? (Takes effect without a restart.)" || return 0
    if sudo_ test -e "$dest.new"; then die "$dest.new exists: a leftover? Look at it and remove it"; fi
    srun cp -r "$src" "$dest.new"
    backup "$dest" move
    srun mv "$dest.new" "$dest"
  else
    confirm "Install the web client in $dest?" || return 0
    srun cp -r "$src" "$dest"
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

DOMAIN='' P='' PORT='' REALM='' SITE='' CONFIG_CHANGED=0 NEED_TLS=0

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

new_service_args() {
  (($# == 2)) || usage
  DOMAIN=${1,,}
  PORT=$2
  [[ $DOMAIN =~ ^([a-z0-9]([a-z0-9-]*[a-z0-9])?\.)+[a-z]([a-z0-9-]*[a-z0-9])?$ ]] ||
    die "not a host name: $1"
  P=${DOMAIN%%.*}
  SITE=${DOMAIN#*.}
  [[ $SITE == *.* ]] || die "the host name needs three labels or more: project.domain.tld"
  [[ $P =~ ^[a-z0-9]+(-[a-z0-9]+)*$ ]] ||
    die "the project name '$P' (the host name's first label) must be lowercase letters, digits and -"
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

main() {
  case ${1:-} in
  install)
    shift
    (($# == 0)) || usage
    cmd_install
    ;;
  new-service)
    shift
    cmd_new_service "$@"
    ;;
  -h | --help | help) usage 0 ;;
  *) usage ;;
  esac
}

if [[ ${BASH_SOURCE[0]} == "$0" ]]; then
  main "$@"
fi
