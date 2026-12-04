#!/bin/sh
# Issue or renew the IP certificate for the dedicated Alfe listener.
set -eu
umask 077
ip=$(python3 -c 'import ipaddress,sys; print(ipaddress.ip_address(sys.argv[1]))' "${1:?expected a server IP}")
dir=/etc/alfeai/tls
install -d -m 0700 "$dir"
exec 9>"$dir/issue.lock"
flock -x 9
tmp=$(mktemp -d "$dir/issue.XXXXXXXX")
trap 'rm -rf -- "$tmp"' EXIT

if [ ! -e "$dir/ca.key" ] && [ ! -e "$dir/ca.pem" ]; then
    openssl ecparam -name prime256v1 -genkey -noout -out "$tmp/ca.key"
    openssl req -new -x509 -sha256 -days 3650 -key "$tmp/ca.key" -out "$tmp/ca.pem" \
        -subj '/CN=AlfeAI private beta CA' \
        -addext 'basicConstraints=critical,CA:TRUE,pathlen:0' \
        -addext 'keyUsage=critical,keyCertSign,cRLSign'
    mv "$tmp/ca.key" "$dir/ca.key"
    mv "$tmp/ca.pem" "$dir/ca.pem"
fi
test -s "$dir/ca.key" && test -s "$dir/ca.pem"
if [ -s "$dir/server.key" ] && [ -s "$dir/server.pem" ] \
    && openssl verify -purpose sslserver -verify_ip "$ip" -CAfile "$dir/ca.pem" "$dir/server.pem" >/dev/null \
    && openssl x509 -in "$dir/server.pem" -checkend 2592000 -noout >/dev/null; then
    exit 0
fi
openssl ecparam -name prime256v1 -genkey -noout -out "$tmp/server.key"
openssl req -new -key "$tmp/server.key" -subj '/CN=AlfeAI' -out "$tmp/server.csr"
cat > "$tmp/extensions" <<EOF
basicConstraints=critical,CA:FALSE
keyUsage=critical,digitalSignature
extendedKeyUsage=serverAuth
subjectAltName=IP:$ip
authorityKeyIdentifier=keyid
EOF
openssl x509 -req -sha256 -days 365 -in "$tmp/server.csr" -CA "$dir/ca.pem" -CAkey "$dir/ca.key" \
    -set_serial "0x$(openssl rand -hex 16)" -extfile "$tmp/extensions" -out "$tmp/server.pem"
openssl verify -purpose sslserver -verify_ip "$ip" -CAfile "$dir/ca.pem" "$tmp/server.pem"
mv "$tmp/server.key" "$dir/server.key"
mv "$tmp/server.pem" "$dir/server.pem"
if systemctl is-active --quiet alfeai-edge.service; then
    systemctl restart alfeai-edge.service
fi
