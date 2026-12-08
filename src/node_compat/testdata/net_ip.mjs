import net, { isIP, isIPv4, isIPv6, SocketAddress, BlockList } from 'node:net';
import * as netBare from 'net';
import tls from 'node:tls';
import dns from 'node:dns';
import dnsP from 'node:dns/promises';
import fs from 'node:fs';
import fsp from 'node:fs/promises';

console.log('same-exports', net.isIP === netBare.isIP, net.Socket === netBare.Socket, typeof tls.connect, typeof dns.lookup, typeof dnsP.lookup, typeof fs.readFileSync, typeof fsp.readFile);

const ips = [
  '', '0.0.0.0', '127.0.0.1', '255.255.255.255', '256.0.0.1', '01.2.3.4', '1.2.3', '1.2.3.4.5', '1.2.3.4.',
  '::', '::1', 'fe80::1', '2001:db8::8a2e:370:7334', '2001:0db8:0000:0000:0000:ff00:0042:8329',
  '::ffff:192.0.2.128', '::ffff:256.0.2.128', '1:2:3:4:5:6:7:8:9', '1::2::3', ':1', '1:', 'gggg::1',
  'localhost', '127.0.0.1:80',
];
for (const ip of ips) {
  console.log('ip', JSON.stringify(ip), isIP(ip), isIPv4(ip), isIPv6(ip));
}

const sa4 = new SocketAddress({ address: '10.0.0.1', port: 5432 });
const sa6 = new SocketAddress({ address: '::1', family: 'ipv6', port: 443 });
console.log('sa', sa4.address, sa4.family, sa4.port, sa6.address, sa6.family, sa6.port);

const bl = new BlockList();
bl.addAddress('10.0.0.1');
bl.addAddress('::1', 'ipv6');
console.log('bl', bl.check('10.0.0.1'), bl.check('10.0.0.2'), bl.check('::1', 'ipv6'));

// Literal IP lookup works locally without host DNS.
const lit4 = await dnsP.lookup('127.0.0.1');
const lit6 = await dnsP.lookup('::1');
const litAll = await dnsP.lookup('127.0.0.1', { all: true });
console.log('dns-lit', JSON.stringify([lit4, lit6, litAll]));

console.log('fs-const', fs.constants.F_OK, fs.constants.R_OK, fs.constants.W_OK, fs.constants.X_OK, fs.constants.COPYFILE_EXCL);
