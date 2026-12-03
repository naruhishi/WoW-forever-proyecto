#!/bin/bash
# Generates bnetserver.conf / worldserver.conf from the .dist files on every start
# (same keys as contrib/linux/configure_server.sh), then starts the requested server.
#
# Usage: entrypoint.sh worldserver|bnetserver|<any command>
set -euo pipefail

ROOT=/opt/trinitycore
ETC="$ROOT/etc"
CERTS="$ROOT/certs"
OVERRIDES="$ROOT/overrides"

: "${DB_HOST:=mysql}"
: "${DB_PORT:=3306}"
: "${DB_USER:=trinity}"
: "${DB_PASSWORD:?DB_PASSWORD must be set}"
: "${PUBLIC_ADDRESS:=127.0.0.1}"
: "${REALM_LOCAL_ADDRESS:=127.0.0.1}"
: "${REALM_LOCAL_SUBNET_MASK:=255.255.255.0}"
: "${REALM_NAME:=Forever}"
: "${REALM_ID:=70}"
: "${LOGIN_HOSTNAME:=trinity.actual.battle.net}"

# setkey <file> <key> <value>: replaces "key = ..." or appends it when the .dist has no such line
# (awk + ENVIRON, so passwords containing & \ | / are written verbatim)
setkey() {
    local file="$1" tmp
    tmp="$(mktemp)"
    K="$2" V="$3" awk '
        BEGIN { k = ENVIRON["K"]; v = ENVIRON["V"]; found = 0 }
        index($0, k) == 1 && substr($0, length(k) + 1) ~ /^[ \t]*=/ { print k " = " v; found = 1; next }
        { print }
        END { if (!found) { print ""; print k " = " v } }
    ' "$file" > "$tmp"
    cat "$tmp" > "$file"
    rm -f "$tmp"
}

# apply_overrides <conf> <name>: "Key = Value" lines from overrides/<name>.conf win over everything
apply_overrides() {
    local file="$1" src="$OVERRIDES/$2.conf" line key value
    [ -f "$src" ] || return 0
    while IFS= read -r line || [ -n "$line" ]; do
        line="${line%%$'\r'}"
        [[ "$line" =~ ^[[:space:]]*(#|$) ]] && continue
        key="$(echo "${line%%=*}" | xargs)"
        value="$(echo "${line#*=}" | sed -E 's/^[[:space:]]+//; s/[[:space:]]+$//')"
        setkey "$file" "$key" "$value"
    done < "$src"
    echo "[entrypoint] applied overrides from $src"
}

db_info() { echo "\"${DB_HOST};${DB_PORT};${DB_USER};${DB_PASSWORD};$1\""; }

mysql_q() {
    MYSQL_PWD="$DB_PASSWORD" mysql -h"$DB_HOST" -P"$DB_PORT" -u"$DB_USER" -N -B -e "$1"
}

wait_for_mysql() {
    echo "[entrypoint] waiting for MySQL at ${DB_HOST}:${DB_PORT}..."
    until mysql_q "SELECT 1" >/dev/null 2>&1; do sleep 2; done
}

# DBC.Locale: DBC_LOCALE if set, else the first language folder found in data/dbc (the client's language)
dbc_locale() {
    local name="${DBC_LOCALE:-}" i
    local -a names=(enUS koKR frFR deDE zhCN zhTW esES esMX ruRU none ptBR itIT)
    if [ -z "$name" ]; then
        if [ -d "$ROOT/data/dbc/enUS" ]; then
            name=enUS
        else
            name="$(ls "$ROOT/data/dbc" 2>/dev/null | head -n1)"
        fi
    fi
    for i in "${!names[@]}"; do
        [ "${names[$i]}" = "$name" ] && { echo "$i"; return; }
    done
    echo 0
}

configure_worldserver() {
    local f="$ETC/worldserver.conf"
    cp "$ETC/worldserver.conf.dist" "$f"
    setkey "$f" LoginDatabaseInfo     "$(db_info auth)"
    setkey "$f" WorldDatabaseInfo     "$(db_info world)"
    setkey "$f" CharacterDatabaseInfo "$(db_info characters)"
    setkey "$f" HotfixDatabaseInfo    "$(db_info hotfixes)"
    setkey "$f" RealmID 70
    setkey "$f" Expansion 0
    setkey "$f" BindIP '"0.0.0.0"'
    setkey "$f" DataDir "\"$ROOT/data\""
    setkey "$f" LogsDir "\"$ROOT/logs\""
    setkey "$f" SourceDirectory '"/src/TrinityCore"'
    setkey "$f" MySQLExecutable '"/usr/bin/mysql"'
    setkey "$f" Network.SkipBuildAuthKeyCheck 1
    setkey "$f" Network.EnterEncryptedModeRegionGroup 8
    setkey "$f" Realm.CfgContentSetID 137
    setkey "$f" Realm.SuperDistrictID 2
    setkey "$f" Updates.EnableDatabases 15
    setkey "$f" Updates.AutoSetup 1
    setkey "$f" DBC.Locale "$(dbc_locale)"
    setkey "$f" mmap.enablePathFinding "${MMAP_PATHFINDING:-0}"
    # PACKET_LOG=1: every world packet in logs/World.pkt (diagnostics only, grows quickly; read with scripts/pkt-dump.py)
    if [ "${PACKET_LOG:-0}" = 1 ]; then
        setkey "$f" PacketLogFile '"World.pkt"'
    fi
    # ~1 million harmless DB warnings per start: file only, not console
    setkey "$f" Logger.sql.sql 5,DBErrors
    setkey "$f" Ra.Enable 0
    # SOAP: used by the account website, reachable only on the internal Docker network (port never published)
    if [ "${SOAP_ENABLED:-0}" = 1 ]; then
        setkey "$f" SOAP.Enabled 1
        setkey "$f" SOAP.IP '"0.0.0.0"'
        setkey "$f" SOAP.Port 7878
    else
        setkey "$f" SOAP.Enabled 0
    fi
    # same gameplay settings as the repack
    setkey "$f" Classic.GuildFinder 1
    setkey "$f" Classic.Shop.Enabled 1
    setkey "$f" AccountInstancesPerHour 5
    setkey "$f" PlayerSave.Stats.MinLevel 1
    set_accepted_builds "$f"
    apply_overrides "$f" worldserver
}

configure_bnetserver() {
    local f="$ETC/bnetserver.conf"
    cp "$ETC/bnetserver.conf.dist" "$f"
    setkey "$f" LoginDatabaseInfo "$(db_info auth)"
    setkey "$f" BindIP '"0.0.0.0"'
    setkey "$f" LoginREST.ExternalAddress "$LOGIN_HOSTNAME"
    setkey "$f" LoginREST.LocalAddress "$LOGIN_HOSTNAME"
    setkey "$f" CertificatesFile "\"$CERTS/forever.cert.pem\""
    setkey "$f" PrivateKeyFile "\"$CERTS/forever.key.pem\""
    setkey "$f" LogsDir "\"$ROOT/logs\""
    setkey "$f" Realm.CfgContentSetID 137
    setkey "$f" Realm.SuperDistrictID 2
    set_accepted_builds "$f"
    apply_overrides "$f" bnetserver
}

check_data() {
    local missing=0 d
    for d in dbc maps vmaps; do
        [ -d "$ROOT/data/$d" ] || { echo "[entrypoint] ERROR: $ROOT/data/$d is missing"; missing=1; }
    done
    [ -f "$ROOT/data/vmaps/GameObjectModels.dtree" ] || { echo "[entrypoint] ERROR: vmaps/GameObjectModels.dtree is missing"; missing=1; }
    if [ "$missing" = 1 ]; then
        echo "[entrypoint] Extract dbc, gt, maps, vmaps (cameras) from the client and put them in ./data (see README)."
        exit 1
    fi
}

check_certs() {
    if [ ! -f "$CERTS/forever.cert.pem" ] || [ ! -f "$CERTS/forever.key.pem" ]; then
        echo "[entrypoint] ERROR: $CERTS/forever.cert.pem and forever.key.pem are required."
        echo "[entrypoint] Generate them with ./scripts/gen-certs.sh (see README)."
        exit 1
    fi
}

# Client builds. The forever branch keeps realm 70 on one protocol build (the last `UPDATE realmlist SET gamebuild` in
# sql/custom/auth, 70707 in 0.1.40) and lets the newer Battle.net builds in through Realm.AlsoAcceptBuilds, which must be
# the same in worldserver.conf and bnetserver.conf. Every build the branch knows has a sql/custom/auth/*_auth_classic_<build>.sql
# file: by default every one newer than the realm build is accepted, so a rebuild on a newer branch takes the new builds in.
# CLIENT_BUILDS (or the older CLIENT_BUILD): extra builds, comma-separated, for a client newer than the branch (experimental).
AUTH_SQL=/src/TrinityCore/sql/custom/auth
OVERRIDE_SQL="$AUTH_SQL/2099_12_31_99_auth_client_build_override.sql"

# realm_build: the realm's gamebuild set by the branch's own auth updates (empty if none)
realm_build() {
    ls "$AUTH_SQL"/*.sql 2>/dev/null | grep -vxF "$OVERRIDE_SQL" | xargs -r -d '\n' cat \
        | sed -nE 's/.*UPDATE `realmlist` SET `gamebuild`=([0-9]+) WHERE `id`=70;.*/\1/p' | tail -n1
}

# known_builds: every client build with a build_info file in the branch, ascending
known_builds() {
    ls "$AUTH_SQL" 2>/dev/null | sed -nE 's/.*_auth_classic(_beta)?_([0-9]+)\.sql$/\2/p' | sort -n -u
}

# extra_builds: CLIENT_BUILDS / CLIENT_BUILD as one build per line (exits on a malformed value)
extra_builds() {
    local list="${CLIENT_BUILDS:-${CLIENT_BUILD:-}}" b
    for b in ${list//,/ }; do
        if ! [[ "$b" =~ ^[0-9]+$ ]]; then
            echo "[entrypoint] ERROR: CLIENT_BUILDS must be build numbers separated by commas (e.g. 71139), got '$list'" >&2
            exit 1
        fi
        echo "$b"
    done
}

# accepted_builds <realm build>: the Realm.AlsoAcceptBuilds value, the known and extra builds newer than the realm's
# (an older build speaks an older protocol: the old default CLIENT_BUILD=70450 is ignored that way)
accepted_builds() {
    local realm="$1"
    { known_builds; extra_builds; } | sort -n -u | awk -v r="${realm:-0}" '$1 > r' | paste -sd, -
}

# write_client_build_override: written as the last sql/custom/auth file, so worldserver's updater applies it (again
# whenever its content changes) before the realm list and the build list are loaded. It also undoes the realm build
# that the older versions of this script forced (CLIENT_BUILD=70450 set realm 70 to 70450, which newer clients refuse).
write_client_build_override() {
    local realm extras b
    realm="$(realm_build)"
    extras="$(extra_builds)"
    {
        echo "-- Generated by the Docker entrypoint (docker/entrypoint.sh), rewritten on every start"
        if [ -n "$realm" ]; then
            echo "UPDATE \`realmlist\` SET \`gamebuild\`=${realm} WHERE \`id\`=70;"
        fi
        for b in $extras; do
            if [ -n "$realm" ] && [ "$b" -le "$realm" ]; then
                echo "[entrypoint] CLIENT_BUILDS: $b ignored (not newer than the realm build $realm)" >&2
                continue
            fi
            known_builds | grep -qx "$b" && continue
            echo "DELETE FROM \`build_info\` WHERE \`build\`=${b};"
            echo "INSERT INTO \`build_info\` (\`build\`,\`majorVersion\`,\`minorVersion\`,\`bugfixVersion\`,\`hotfixVersion\`) VALUES (${b},1,60,1,NULL);"
        done
    } > "$OVERRIDE_SQL"
    echo "[entrypoint] realm 70 build ${realm:-unchanged}, also accepted: $(accepted_builds "$realm")"
}

# set_accepted_builds <conf>
set_accepted_builds() {
    setkey "$1" Realm.AlsoAcceptBuilds "\"$(accepted_builds "$(realm_build)")\""
}

# The realm row is created by the auth updates that worldserver applies on its first start.
update_realmlist() {
    echo "[entrypoint] waiting for realm ${REALM_ID} in auth.realmlist (worldserver creates it on first start)..."
    until [ "$(mysql_q "SELECT COUNT(*) FROM auth.realmlist WHERE id=${REALM_ID}" 2>/dev/null || echo 0)" = "1" ]; do
        sleep 5
    done
    mysql_q "UPDATE auth.realmlist SET name='${REALM_NAME//\'/\'\'}', address='${PUBLIC_ADDRESS}', \
        localAddress='${REALM_LOCAL_ADDRESS}', localSubnetMask='${REALM_LOCAL_SUBNET_MASK}' WHERE id=${REALM_ID}"
    echo "[entrypoint] realm ${REALM_ID}: address=${PUBLIC_ADDRESS} localAddress=${REALM_LOCAL_ADDRESS}"
}

extra_builds >/dev/null   # stops here on a malformed CLIENT_BUILDS

case "${1:-worldserver}" in
    worldserver)
        shift || true
        configure_worldserver
        write_client_build_override
        check_data
        wait_for_mysql
        exec "$ROOT/bin/worldserver" -c "$ETC/worldserver.conf" "$@"
        ;;
    bnetserver)
        shift || true
        configure_bnetserver
        check_certs
        wait_for_mysql
        update_realmlist
        exec "$ROOT/bin/bnetserver" -c "$ETC/bnetserver.conf" "$@"
        ;;
    *)
        exec "$@"
        ;;
esac
