#!/bin/sh
# Installs the qa service on Linux from a release folder that holds `qa`, `app/` and `deploy/`.
# Usage: sudo ./install.sh [release-folder]
set -eu
src="${1:-.}"
[ "$(id -u)" -eq 0 ] || { echo "Run as root (sudo)." >&2; exit 1; }
for f in "$src/qa" "$src/deploy/qa-server.service" "$src/deploy/qa.env.example"; do
  [ -e "$f" ] || { echo "Missing $f" >&2; exit 1; }
done
echo "This will: install qa and the sidecar to /opt/qa, a qa user, /etc/qa and the systemd unit."
id qa >/dev/null 2>&1 || useradd --system --home-dir /var/lib/qa --shell /usr/sbin/nologin qa
mkdir -p /opt/qa /etc/qa /var/lib/qa/runs
install -m 0755 "$src/qa" /opt/qa/qa
ln -sf /opt/qa/qa /usr/local/bin/qa
[ -d "$src/app" ] && cp -r "$src/app" /opt/qa/
chown -R qa:qa /var/lib/qa
[ -e /etc/qa/qa.env ] || install -m 0640 -o root -g qa "$src/deploy/qa.env.example" /etc/qa/qa.env.example
install -m 0644 "$src/deploy/qa-server.service" /etc/systemd/system/qa-server.service
systemctl daemon-reload
if [ -e /etc/qa/qa.env ]; then
  systemctl enable --now qa-server
  echo "qa-server is running."
else
  systemctl enable qa-server
  echo "Not started: copy /etc/qa/qa.env.example to /etc/qa/qa.env, fill it in, then: systemctl start qa-server"
fi
