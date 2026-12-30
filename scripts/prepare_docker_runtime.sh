#!/usr/bin/env bash
# Linux counterpart of scripts/prepare_docker_runtime.ps1.
#
# Generates the protected Docker runtime environment files that compose.yml
# requires: .runtime/docker/postgres.env and .runtime/docker/backend.env.
#
# Contract kept identical to the PowerShell version:
#   - postgres.env only receives POSTGRES_DB / POSTGRES_USER / POSTGRES_PASSWORD.
#   - backend.env receives the assembled connection URL plus application
#     secrets, and never a bare POSTGRES_PASSWORD variable name.
#   - Values are preserved across runs unless --force is given.
#   - Secrets are never echoed.

set -euo pipefail

PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RUNTIME_ENV_PATH="$PROJECT_ROOT/.runtime/docker/backend.env"
POSTGRES_ENV_PATH="$PROJECT_ROOT/.runtime/docker/postgres.env"
FORCE=0

usage() {
    cat <<'EOF'
Usage: scripts/prepare_docker_runtime.sh [--force] [--runtime-env PATH] [--postgres-env PATH]

  --force               Regenerate secrets even when the runtime files exist.
  --runtime-env PATH    Override .runtime/docker/backend.env.
  --postgres-env PATH   Override .runtime/docker/postgres.env.
EOF
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --force) FORCE=1; shift ;;
        --runtime-env) RUNTIME_ENV_PATH="${2:?--runtime-env requires a path}"; shift 2 ;;
        --postgres-env) POSTGRES_ENV_PATH="${2:?--postgres-env requires a path}"; shift 2 ;;
        -h|--help) usage; exit 0 ;;
        *) echo "Unknown argument: $1" >&2; usage >&2; exit 2 ;;
    esac
done

# Reads NAME=value from a dotenv-style file, honouring the same loose syntax as
# the PowerShell reader (optional surrounding whitespace and quotes).
read_env_value() {
    local file="$1" name="$2" line value
    [ -f "$file" ] || return 1
    while IFS= read -r line || [ -n "$line" ]; do
        line="${line%$'\r'}"
        [[ "$line" =~ ^[[:space:]]*([A-Za-z_][A-Za-z0-9_]*)[[:space:]]*=[[:space:]]*(.*)$ ]] || continue
        [ "${BASH_REMATCH[1]}" = "$name" ] || continue
        value="${BASH_REMATCH[2]}"
        if [ "${#value}" -ge 2 ]; then
            case "$value" in
                \"*\") value="${value:1:${#value}-2}" ;;
                \'*\') value="${value:1:${#value}-2}" ;;
            esac
        fi
        printf '%s' "$value"
        return 0
    done < "$file"
    return 1
}

# Resolves the first non-empty value across the ordered candidate sources.
first_configured_value() {
    local name="$1" default_value="$2" value
    shift 2
    for source in "$@"; do
        value="$(read_env_value "$source" "$name" 2>/dev/null || true)"
        if [ -n "$value" ]; then
            printf '%s' "$value"
            return 0
        fi
    done
    printf '%s' "$default_value"
}

new_random_secret() {
    openssl rand -base64 48 | tr -d '\n'
}

urlencode() {
    python3 -c 'import sys, urllib.parse; sys.stdout.write(urllib.parse.quote(sys.argv[1], safe=""))' "$1"
}

assert_env_value() {
    local name="$1" value="$2"
    case "$value" in
        *$'\n'*|*$'\r'*)
            echo "Refusing to write $name: value contains a line break." >&2
            exit 1
            ;;
    esac
}

write_private_file() {
    local path="$1"
    shift
    local tmp
    tmp="$(mktemp "${path}.XXXXXX")"
    chmod 0600 "$tmp"
    printf '%s\n' "$@" > "$tmp"
    mv -f "$tmp" "$path"
    chmod 0600 "$path"
}

for directory in "$(dirname "$RUNTIME_ENV_PATH")" "$(dirname "$POSTGRES_ENV_PATH")"; do
    mkdir -p "$directory"
    chmod 0700 "$directory"
done

if [ -f "$RUNTIME_ENV_PATH" ] && [ -f "$POSTGRES_ENV_PATH" ] && [ "$FORCE" -ne 1 ]; then
    chmod 0600 "$RUNTIME_ENV_PATH" "$POSTGRES_ENV_PATH"
    echo "Docker runtime environments already exist: $RUNTIME_ENV_PATH, $POSTGRES_ENV_PATH"
    exit 0
fi

DOTENV_PATH="$PROJECT_ROOT/.env"

# Existing container values win so a live deployment is never silently rotated.
CONTAINER_ENV_PATH=""
if command -v docker >/dev/null 2>&1 && docker inspect bill-analyser-postgres >/dev/null 2>&1; then
    CONTAINER_ENV_PATH="$(mktemp)"
    chmod 0600 "$CONTAINER_ENV_PATH"
    docker inspect --format '{{range .Config.Env}}{{println .}}{{end}}' bill-analyser-postgres > "$CONTAINER_ENV_PATH"
    trap 'rm -f "${CONTAINER_ENV_PATH:-}"' EXIT
fi

SOURCES=()
[ -n "$CONTAINER_ENV_PATH" ] && SOURCES+=("$CONTAINER_ENV_PATH")
SOURCES+=("$RUNTIME_ENV_PATH" "$DOTENV_PATH")

postgres_db="$(first_configured_value POSTGRES_DB "" "${SOURCES[@]}")"
[ -n "$postgres_db" ] || postgres_db="$(first_configured_value BILL_ANALYSER_POSTGRES_DB bill_analyser "${SOURCES[@]}")"

postgres_user="$(first_configured_value POSTGRES_USER "" "${SOURCES[@]}")"
[ -n "$postgres_user" ] || postgres_user="$(first_configured_value BILL_ANALYSER_POSTGRES_USER bill_analyser "${SOURCES[@]}")"

postgres_password="$(first_configured_value POSTGRES_PASSWORD "" "${SOURCES[@]}")"
[ -n "$postgres_password" ] || postgres_password="$(first_configured_value BILL_ANALYSER_POSTGRES_PASSWORD "" "${SOURCES[@]}")"
[ -n "$postgres_password" ] || postgres_password="$(new_random_secret)"

postgres_url="postgres://$(urlencode "$postgres_user"):$(urlencode "$postgres_password")@postgres:5432/$(urlencode "$postgres_db")"

# config/server.json keeps a legacy jwt_secret; reuse it when present.
SERVER_CONFIG_PATH="$PROJECT_ROOT/config/server.json"
jwt_secret="$(first_configured_value BILL_ANALYSER_AUTH_JWT_SECRET "" "$RUNTIME_ENV_PATH" "$DOTENV_PATH")"
if [ -z "$jwt_secret" ] && [ -f "$SERVER_CONFIG_PATH" ]; then
    jwt_secret="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("jwt_secret","") or "")' "$SERVER_CONFIG_PATH")"
fi
if [ -z "$jwt_secret" ]; then
    jwt_secret="$(first_configured_value JWT_SECRET_KEY "" "$RUNTIME_ENV_PATH" "$DOTENV_PATH")"
fi
[ -n "$jwt_secret" ] || jwt_secret="$(new_random_secret)"

declare -a backend_lines=(
    "BILL_ANALYSER_POSTGRES_URL=$postgres_url"
    "BILL_ANALYSER_AUTH_JWT_SECRET=$jwt_secret"
    "BILL_ANALYSER_IMPORT_CONFIRM_RECEIPT_READ_SOURCE=$(first_configured_value BILL_ANALYSER_IMPORT_CONFIRM_RECEIPT_READ_SOURCE typed_v1 "$DOTENV_PATH")"
    "BILL_ANALYSER_LLM_BASE_URL_ALLOWLIST=$(first_configured_value BILL_ANALYSER_LLM_BASE_URL_ALLOWLIST "" "$RUNTIME_ENV_PATH" "$DOTENV_PATH")"
)

OPTIONAL_BACKEND_NAMES=(
    BILL_ANALYSER_OPERATION_PASSWORD
    BILL_ANALYSER_BACKUP_ENCRYPTION_KEY
    BILL_ANALYSER_TRUSTED_USER_HEADER_SECRET
    BILL_ANALYSER_AUTH_JWT_ALGORITHM
    BILL_ANALYSER_AUTH_JWT_EXPIRATION_DAYS
    BILL_ANALYSER_AUTH_REFRESH_TOKEN_EXPIRATION_DAYS
    BILL_ANALYSER_AUTH_MAX_LOGIN_ATTEMPTS
    BILL_ANALYSER_AUTH_LOCKOUT_DURATION_MINUTES
    BILL_ANALYSER_AUTH_ENABLE_USER_REGISTRATION
    BILL_ANALYSER_AUTH_REQUIRE_EMAIL_VERIFICATION
    BILL_ANALYSER_HTTP_TIMEOUT_MS
    BILL_ANALYSER_HTTP_BODY_LIMIT_BYTES
    BILL_ANALYSER_WEAVIATE_API_KEY
    BILL_ANALYSER_WEAVIATE_COLLECTION_PREFIX
    BILL_ANALYSER_WEAVIATE_TIMEOUT_MS
    BILL_ANALYSER_WEAVIATE_RETRY_ATTEMPTS
    BILL_ANALYSER_WEAVIATE_BATCH_SIZE
    BILL_ANALYSER_WEAVIATE_VECTOR_DIMENSIONS
    BILL_ANALYSER_LLM_TOKEN_URL_ALLOWLIST
    BILL_ANALYSER_BACKUP_SYNC_ENDPOINT_ALLOWLIST
)

for name in "${OPTIONAL_BACKEND_NAMES[@]}"; do
    value="$(first_configured_value "$name" "" "$RUNTIME_ENV_PATH" "$DOTENV_PATH")"
    if [ -n "$value" ]; then
        assert_env_value "$name" "$value"
        backend_lines+=("$name=$value")
    fi
done

assert_env_value POSTGRES_DB "$postgres_db"
assert_env_value POSTGRES_USER "$postgres_user"
assert_env_value POSTGRES_PASSWORD "$postgres_password"

mkdir -p "$PROJECT_ROOT/data" "$PROJECT_ROOT/backup"

write_private_file "$POSTGRES_ENV_PATH" \
    "POSTGRES_DB=$postgres_db" \
    "POSTGRES_USER=$postgres_user" \
    "POSTGRES_PASSWORD=$postgres_password"

write_private_file "$RUNTIME_ENV_PATH" "${backend_lines[@]}"

echo "Prepared protected Docker runtime environments: $RUNTIME_ENV_PATH, $POSTGRES_ENV_PATH"
