#!/bin/sh
# Loads Solune into a Dolibarr installed by the dolidock chart.
#
#   CONTEXT=docker-desktop NAMESPACE=solune-dolibarr migration/run.sh all
#
# Commands:
#   all [n]      start from an empty Dolibarr, then load everything (or only the
#                first and last n documents of each kind, as a rehearsal)
#   load [n]     load, or continue an interrupted load
#   log          show the progress of the load
#   dump         save the database and the documents
#   restore [db] load the saved database, by default into a scratch one
#   banks        write the bank details again, after a restore on another address
#   descriptions write the labels and descriptions of the bills of materials again
#
# The cluster must be named: there is no default, so that the script can never
# reach another cluster than the intended one.
set -eu

: "${CONTEXT:?set CONTEXT to the kubectl context of the target cluster}"
: "${NAMESPACE:?set NAMESPACE to the namespace of the Dolibarr release}"
here=$(cd "$(dirname "$0")" && pwd)
SOURCE=${SOURCE:-$here/../data/solune.db}
# This folder is ignored by git: dumps contain customer data.
OUT=${OUT:-$here/../data/dolibarr}
WORK=/tmp/solune

# Every kubectl call goes through here, so none can forget the context.
kube() { kubectl --context "$CONTEXT" -n "$NAMESPACE" "$@"; }

# Runs a command as the web server user: files created as root would later be
# refused to the web interface.
web() { kube exec deploy/dolidock -c dolidock -- su -s /bin/sh www-data -c "$1"; }

# Runs a MySQL client tool with the password of the pod, which is never displayed
# nor written to disk. MYSQL_PWD avoids the password showing up in the process list.
# shellcheck disable=SC2016 # the variable is the one of the pod, not of this computer
mysql_tool() { kube exec -i deploy/mysql -- sh -c 'MYSQL_PWD=$MYSQL_ROOT_PASSWORD; export MYSQL_PWD; '"$1"; }

# Name of the Dolibarr database, read from the pod as the chart lets it be changed.
database() { kube exec deploy/mysql -- printenv MYSQL_DATABASE; }

# Copies the scripts, and the source only when it changed (it is the largest file).
upload() {
    web "mkdir -p $WORK"
    for file in "$here"/*.php; do
        # shellcheck disable=SC2094 # written in the pod, read here: two different files
        kube exec -i deploy/dolidock -c dolidock -- sh -c "cat > $WORK/$(basename "$file")" < "$file"
    done
    # The size is not enough: updating a table often leaves it unchanged.
    sum=$(shasum -a 256 < "$SOURCE" | cut -d ' ' -f 1)
    if [ "$(web "sha256sum $WORK/solune.db 2>/dev/null | cut -d ' ' -f 1")" != "$sum" ]; then
        kube exec -i deploy/dolidock -c dolidock -- sh -c "cat > $WORK/solune.db" < "$SOURCE"
    fi
}

# Starts the load inside the pod, detached: a lost connection must not stop it.
load() {
    upload
    # A second loader would create everything twice.
    if web "pgrep -f 'load[.]php'" > /dev/null 2>&1; then
        echo "a load is already running" >&2
        exit 1
    fi
    web "cd $WORK && php setup.php"
    # Documents loaded by an interrupted run are not visited again, so their lines
    # of the report are kept. Its failures are obsolete: those records are tried again.
    web "cd $WORK; [ ! -f report.tsv ] || sed -i '/^failure/d' report.tsv"
    web "cd $WORK; nohup php -d memory_limit=-1 -d display_errors=stderr -d error_reporting=1 load.php solune.db report.tsv ${1:-0} > load.log 2>&1 &"
}

# Waits for the end of the load, showing one line per finished step, and fetches the report.
follow() {
    shown=0
    while :; do
        # grep, not tail -f: each call is short, so a cut connection is harmless.
        web "tail -n +$((shown + 1)) $WORK/load.log" > "$OUT/.part"
        # Dolibarr's classes warn about properties they read without need; the
        # command "log" still shows everything.
        grep -v '^$\|^Warning' "$OUT/.part" || true
        shown=$((shown + $(wc -l < "$OUT/.part")))
        web "pgrep -f 'load[.]php'" > /dev/null 2>&1 || break
        sleep 5
    done
    rm -f "$OUT/.part"
    # The bulk steps report the same cases again when a load is resumed.
    web "head -1 $WORK/report.tsv; tail -n +2 $WORK/report.tsv | sort -u" > "$OUT/report.tsv"
    # A crash also ends the process; only this word proves that every step ran.
    web "grep FINISHED $WORK/load.log"
}

# Saves the instance as it was before the first load, then puts it back at each new start.
fresh() {
    db=$(database)
    # One saved state per instance: restoring the one of another cluster would
    # replace its administrator and its settings.
    base="$OUT/base-$CONTEXT-$NAMESPACE.sql.gz"
    # Third parties that do not come from Solune mean that people work here:
    # this command would erase their data.
    foreign=$(mysql_tool "mysql -uroot -N -e \"SELECT COUNT(*) FROM $db.llx_societe WHERE COALESCE(import_key, '') <> 'solune'\"")
    if [ "$foreign" != 0 ]; then
        echo "refused: $foreign third parties of this Dolibarr were not loaded from Solune" >&2
        exit 1
    fi
    if [ ! -f "$base" ]; then
        upload
        web "cd $WORK && php setup.php"
        mysql_tool "mysqldump -uroot --single-transaction --no-tablespaces $db" | gzip > "$base.part"
        # Renamed when complete, so that an interrupted copy is never taken for a valid one.
        mv "$base.part" "$base"
    fi
    mysql_tool "mysql -uroot -e 'DROP DATABASE $db; CREATE DATABASE $db CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci'"
    gunzip -c "$base" | mysql_tool "mysql --default-character-set=utf8mb4 -uroot $db"
    # Pictures and report of the previous load.
    web "rm -rf /var/www/dolidock/documents/produit/* $WORK/report.tsv"
}

mkdir -p "$OUT"
chmod 700 "$OUT"
case "${1:-}" in
    all)
        fresh
        load "${2:-0}"
        follow
        ;;
    load)
        load "${2:-0}"
        follow
        ;;
    log)
        web "cat $WORK/load.log"
        ;;
    dump)
        mysql_tool "mysqldump -uroot --single-transaction --no-tablespaces $(database)" | gzip > "$OUT/dolibarr.sql.gz"
        # Sessions are open logins, not documents. Logs are written all the time,
        # which tar would report as an error.
        web "tar -C /var/www/dolidock -cf - --exclude='*.log' --exclude=documents/sessions documents" | gzip > "$OUT/documents.tar.gz"
        ls -l "$OUT"
        ;;
    restore)
        target=${2:-solune_restore}
        mysql_tool "mysql -uroot -e 'DROP DATABASE IF EXISTS $target; CREATE DATABASE $target CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci'"
        gunzip -c "$OUT/dolibarr.sql.gz" | mysql_tool "mysql --default-character-set=utf8mb4 -uroot $target"
        ;;
    banks)
        upload
        web "cd $WORK && php load.php solune.db report-banks.tsv 0 banks"
        ;;
    descriptions)
        upload
        web "cd $WORK && php load.php solune.db report-descriptions.tsv 0 descriptions"
        ;;
    *)
        # Shows the header of this file, the only place where the commands are described.
        sed -n '2,/^set/p' "$0" | sed '$d; s/^# \{0,1\}//'
        exit 2
        ;;
esac
