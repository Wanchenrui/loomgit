"""Run a local regression under Linux strace and check the process tree for IP traffic."""
import argparse
import ipaddress
import json
from pathlib import Path
import re
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("report", type=Path)
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        trace = Path(directory) / "network"
        result = subprocess.run(["strace", "-f", "--seccomp-bpf", "-qq", "-s", "0",
                                 "-e", "trace=connect,sendto,sendmsg,sendmmsg",
                                 "-o", str(trace), "--", *args.command])
        external, loopback = [], 0
        for line in trace.read_text(errors="replace").splitlines():
            if "sa_family=AF_INET" not in line:
                continue
            addresses = re.findall(r'inet_addr\("([^"]+)"\)|inet_pton\(AF_INET6, "([^"]+)"', line)
            if not addresses:
                raise RuntimeError("Unrecognized IP socket address in strace output")
            for ipv4, ipv6 in addresses:
                address = ipaddress.ip_address(ipv4 or ipv6)
                if (getattr(address, "ipv4_mapped", None) or address).is_loopback:
                    loopback += 1
                else:
                    external.append(str(address))
        report = {"command": args.command, "exitCode": result.returncode,
                  "loopbackAttempts": loopback, "externalAttempts": len(external),
                  "externalAddresses": sorted(set(external))}
        args.report.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        print(json.dumps(report))
        return result.returncode or int(bool(external))


if __name__ == "__main__":
    raise SystemExit(main())
