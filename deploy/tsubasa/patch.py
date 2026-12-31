"""Apply the account policy hooks to a verified, disposable 314.03 source tree.
Required Notice: Copyright 2026 AFK-in-RL (https://github.com/AFK-in-RL)
https://polyformproject.org/licenses/noncommercial/1.0.0/
"""
from pathlib import Path
import shutil


def edit(file, old, new):
    path = Path(file + '.go')
    src = path.read_text()
    if src.count(old) != 1:
        raise SystemExit(f'Unexpected Tsubasa source in {file} at {old!r}')
    path.write_text(src.replace(old, new))


for name in ['limits', 'limits_test']:
    shutil.copyfile(Path(__file__).with_name(name + '.go.in'), 'relay/' + name + '.go')
edit('relay/peers', 'type Peer struct {', '''type Peer struct {
    SpeedMbps, DeviceLimit int
    OtherIPs []netip.Addr''')
edit('relay/peers', 'type serverKey struct {', 'type serverKey struct {\n limits accountLimits')
edit('relay/peers', 'return sk\n}', 'sk.limits.configure(p)\n return sk\n}')
edit('cmd/tsubasa-tun/peers', 'field != "to" {', 'field != "to" && field != "speed_mbps" && field != "device_limit" && field != "other_ips" {')
edit('cmd/tsubasa-tun/peers', 'ips := d.Strs(name + ".ips")', '''p.SpeedMbps = d.Int(name+".speed_mbps", 0)
    p.DeviceLimit = d.Int(name+".device_limit", 0)
    for _, raw := range d.Strs(name+".other_ips") {
        ip, err := netip.ParseAddr(raw)
        if err != nil { return nil, err }
        p.OtherIPs = append(p.OtherIPs, ip)
    }
    ips := d.Strs(name + ".ips")''')
edit('relay/users', '"net"', '"net"\n "net/netip"')
edit('relay/users', 'type UserStat struct {', 'type UserStat struct {\n Devices []netip.Addr')
edit('relay/users', 'st.Sessions += n', 'st.Sessions += n\n st.Devices = append(st.Devices, sk.limits.addresses()...)')
edit('relay/users', 'kept[i] = true', 'sk.limits.configure(peers[i])\n kept[i] = true')
edit('cmd/tsubasa-tun/control', '"sessions": u.Sessions', '"devices": append([]netip.Addr{}, u.Devices...), "sessions": u.Sessions')
relay = 'relay/relay'
edit(relay, 's.registerHub(ss, pkt)', 'ss.key.limits.remember(pkt, ss)\n s.registerHub(ss, pkt)')
edit('relay/hub', 'return func(reply []byte, out *outgoing) {', '''return func(reply []byte, out *outgoing) {
        ss := ss.key.limits.recipient(reply, ss)''')
edit(relay, 'if w.key.to != "" && !sess.Has(crypto.CapCarry) {', '''if !w.key.allow(addr, 0, false, time.Now()) { return }
    if w.key.to != "" && !sess.Has(crypto.CapCarry) {''')
edit(relay, 'ss.in.Add(uint64(len(pkt)))', '')
edit(relay, 'if behind {\n\t\tss.cameBack(path, addr)', '''if !ss.key.allow(addr, len(pkt), false, now) { return }
    ss.in.Add(uint64(len(pkt)))
    if behind {
        ss.cameBack(path, addr)''')
edit(relay, 'ss.out.Add(uint64(len(b)))', '''if ss.link != nil && !ss.key.allow(addr, len(b), true, time.Now()) { return nil }
    ss.out.Add(uint64(len(b)))''')
edit(relay, 'addr = ss.leaving(b, addr)', 'addr = ss.leaving(b, addr)\n if addr == nil { return nil,nil }')
edit(relay, 'b, addr = s.outbound(ss, b, addr)', 'b, addr = s.outbound(ss, b, addr)\n if addr == nil { return 0,nil }')
for file, call, check in [
    ('together', 'w, to := t.s.outbound(ss, w, peer)', 'if to == nil { return }'),
    ('hold', 'w, to := s.outbound(ss, w, peer)', 'if to == nil { continue }'),
    ('streams', 'w, peer = s.outbound(ss, w, peer)', 'if peer == nil { return nil }'),
    ('streams', 'to := ss.leaving(w[wrapRoom:], peer)', 'if to == nil { continue }'),
    ('together', 'to := ss.leaving(w[wrapRoom:], peer)', 'if to == nil { continue }'),
]:
    edit('relay/' + file, call, call + '\n' + check)
edit('relay/streams', 'err := st.batch.write(st.wires, st.addrs, ss.link.PeerAnnounced(crypto.Cap312))', '''var err error
    if len(st.wires)>0 { err = st.batch.write(st.wires, st.addrs, ss.link.PeerAnnounced(crypto.Cap312)) }''')
