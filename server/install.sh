#!/bin/sh
set -eu
cd "$(dirname "$0")"
test "$(id -u)" = 0
test "$(stat -c '%U:%a' /etc/alfeai/ai.env)" = root:600
command -v nginx >/dev/null
command -v openssl >/dev/null
expected_ca=${ALFE_PUBLIC_CA:-../native/assets/alfe-gateway-ca.pem}
test -r "$expected_ca" && test -r /etc/alfeai/tls/ca.pem || {
    echo 'Restore the Alfe CA used by the desktop release before installing.' >&2
    exit 1
}
expected_fingerprint=$(openssl x509 -in "$expected_ca" -noout -fingerprint -sha256)
server_fingerprint=$(openssl x509 -in /etc/alfeai/tls/ca.pem -noout -fingerprint -sha256)
test "$expected_fingerprint" = "$server_fingerprint" || {
    echo 'The server CA differs from the one trusted by the desktop release.' >&2
    exit 1
}
python3 -B -m unittest discover -q -p 'test_*.py'
if ! getent passwd alfeai-svc >/dev/null; then
    useradd --system --user-group --no-create-home --home-dir /var/lib/alfeai \
        --shell /usr/sbin/nologin alfeai-svc
fi

install -d -m 0755 /opt/alfeai
install -m 0644 gateway.py responses_api.py nginx.conf issue-tls.sh /opt/alfeai/
install -m 0644 alfeai.service alfeai-edge.service alfeai-tls.service alfeai-tls.timer /etc/systemd/system/
/bin/sh /opt/alfeai/issue-tls.sh 78.17.221.62
systemctl daemon-reload
systemctl enable alfeai.service alfeai-edge.service alfeai-tls.timer
systemctl restart alfeai.service alfeai-edge.service
systemctl start alfeai-tls.timer
systemctl is-active --quiet alfeai.service
systemctl is-active --quiet alfeai-edge.service
