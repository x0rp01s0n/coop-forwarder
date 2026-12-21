#!/usr/bin/env bash
set -euo pipefail

# Required: set COOP_ENDPOINTS_REPO to your own endpoints repo, e.g.:
#   export COOP_ENDPOINTS_REPO="git@github.com:<you>/<your-endpoints-repo>.git"
REPO_URL="${COOP_ENDPOINTS_REPO:?COOP_ENDPOINTS_REPO must be set}"
REPO_DIR="${COOP_ENDPOINTS_DIR:-/var/lib/coop-endpoint-sync}"
DEPLOY_KEY="${COOP_DEPLOY_KEY:-/etc/coop-forwarder/deploy_key}"
REGION="${COOP_REGION:-eu-central}"
PORT="${COOP_PORT:-27800}"

export GIT_SSH_COMMAND="ssh -i ${DEPLOY_KEY} -o IdentitiesOnly=yes -o StrictHostKeyChecking=accept-new -o UserKnownHostsFile=/etc/coop-forwarder/known_hosts"

CURRENT_IP="$(curl -4 -fsS --max-time 5 https://api.ipify.org | tr -d '[:space:]')"
if ! [[ "${CURRENT_IP}" =~ ^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "error: failed to detect valid public IPv4 (got '${CURRENT_IP}')" >&2
  exit 1
fi

CURRENT_IPV6="$(curl -6 -fsS --max-time 5 https://api6.ipify.org 2>/dev/null | tr -d '[:space:]' || true)"
if [ -n "${CURRENT_IPV6}" ] && ! [[ "${CURRENT_IPV6}" =~ ^[0-9a-fA-F:]+$ ]]; then
  CURRENT_IPV6=""
fi

if [ ! -d "${REPO_DIR}/.git" ]; then
  rm -rf "${REPO_DIR}"
  git clone --depth 1 "${REPO_URL}" "${REPO_DIR}"
else
  git -C "${REPO_DIR}" fetch --depth 1 origin main
  git -C "${REPO_DIR}" reset --hard origin/main
fi

EXISTING_HOST=""
EXISTING_IPV6=""
if [ -f "${REPO_DIR}/endpoints.json" ]; then
  EXISTING_HOST="$(grep -oE '"host"[[:space:]]*:[[:space:]]*"[^"]+"' "${REPO_DIR}/endpoints.json" | head -n1 | sed -E 's/.*"([^"]+)"$/\1/' || true)"
  EXISTING_IPV6="$(grep -oE '"ipv6"[[:space:]]*:[[:space:]]*"[^"]+"' "${REPO_DIR}/endpoints.json" | head -n1 | sed -E 's/.*"([^"]+)"$/\1/' || true)"
fi

if [ "${EXISTING_HOST}" = "${CURRENT_IP}" ] && [ "${EXISTING_IPV6}" = "${CURRENT_IPV6}" ]; then
  echo "coop-endpoint-sync: endpoints unchanged (v4=${CURRENT_IP}, v6=${CURRENT_IPV6:-none}), nothing to push."
  exit 0
fi

NOW_UTC="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
if [ -n "${CURRENT_IPV6}" ]; then
  cat > "${REPO_DIR}/endpoints.json" <<EOF
{
  "version": 1,
  "updated_at": "${NOW_UTC}",
  "servers": [
    {
      "region": "${REGION}",
      "host": "${CURRENT_IP}",
      "ipv6": "${CURRENT_IPV6}",
      "port": ${PORT}
    }
  ]
}
EOF
else
  cat > "${REPO_DIR}/endpoints.json" <<EOF
{
  "version": 1,
  "updated_at": "${NOW_UTC}",
  "servers": [
    {
      "region": "${REGION}",
      "host": "${CURRENT_IP}",
      "port": ${PORT}
    }
  ]
}
EOF
fi

git -C "${REPO_DIR}" config user.name "coop-forwarder-bot"
git -C "${REPO_DIR}" config user.email "coop-forwarder-bot@users.noreply.github.com"
git -C "${REPO_DIR}" add endpoints.json
git -C "${REPO_DIR}" commit -m "chore: update ${REGION} endpoint (v4=${CURRENT_IP}, v6=${CURRENT_IPV6:-none})"
git -C "${REPO_DIR}" push origin main
echo "coop-endpoint-sync: updated endpoint (v4=${CURRENT_IP}, v6=${CURRENT_IPV6:-none}, port=${PORT})."
