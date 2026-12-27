"""Final test: the 36 reproducible in-scope errors from the new 200-error sample.
Written before running ErrorObserver on any of them; run once, no changes afterwards."""
import json
import sys

from repro import run_scenario

HOST_LINE_OFF = "cp /etc/hosts /tmp/hosts.bak && grep -v \"$(hostname)\" /tmp/hosts.bak > /etc/hosts"
HOST_LINE_ON = "cp /tmp/hosts.bak /etc/hosts"
CDROM_ON = "cp /etc/apt/sources.list /tmp/sources.list.bak && echo 'deb cdrom:[{0}]/ {1} main' >> /etc/apt/sources.list"
CDROM_OFF = "cp /tmp/sources.list.bak /etc/apt/sources.list"
DEB = ("rm -rf /tmp/demo && mkdir -p /tmp/demo/DEBIAN && printf 'Package: demo-tool\\nVersion: 1.0\\nArchitecture: all\\n"
       "Maintainer: t <t@t>\\nDepends: {0}\\nDescription: demo\\n' > /tmp/demo/DEBIAN/control && dpkg-deb -b /tmp/demo {1} >/dev/null")

SCENARIOS = [
    {"id": "9 @reboot typed in shell", "trigger": "@reboot xinput set-prop 12 146 2.4", "apply": False},
    {"id": "24 env node missing", "setup": ["mv /usr/local/bin/node /tmp/node.local; apt-get remove -y -qq nodejs 2>/dev/null; printf '#!/usr/bin/env node\\nconsole.log(1)\\n' > /usr/local/bin/lessc-demo && chmod 755 /usr/local/bin/lessc-demo"], "trigger": "lessc-demo", "teardown": ["rm -f /usr/local/bin/lessc-demo; apt-get remove -y -qq nodejs; apt-get autoremove -y -qq; mv /tmp/node.local /usr/local/bin/node"]},
    {"id": "25 locale not generated", "trigger": "LANG=zh_CN.UTF-8 LC_ALL=zh_CN.UTF-8 locale", "verify": "! (LANG=zh_CN.UTF-8 LC_ALL=zh_CN.UTF-8 locale 2>&1 | grep -q 'Cannot set')", "teardown": ["sed -i '/zh_CN/d' /etc/locale.gen 2>/dev/null; locale-gen --purge >/dev/null 2>&1; true"]},
    {"id": "31 lampp not on PATH", "setup": ["mkdir -p /opt/lampp && printf '#!/bin/sh\\necho started\\n' > /opt/lampp/lampp && chmod 755 /opt/lampp/lampp"], "trigger": "lampp start", "apply": False, "teardown": ["rm -rf /opt/lampp"]},
    {"id": "34 env python missing", "setup": ["mv /usr/bin/python /tmp/python.usr; mv /usr/local/bin/python /tmp/python.local; printf '#!/usr/bin/env python\\nprint(1)\\n' > /usr/local/bin/gdk-demo && chmod 755 /usr/local/bin/gdk-demo; apt-get remove -y -qq python-is-python3 2>/dev/null; true"], "trigger": "gdk-demo", "teardown": ["rm -f /usr/local/bin/gdk-demo; apt-get remove -y -qq python-is-python3 2>/dev/null; mv /tmp/python.usr /usr/bin/python; mv /tmp/python.local /usr/local/bin/python"]},
    {"id": "47 mingw32", "trigger": "sudo apt-get install -y mingw32", "apply": False},
    {"id": "50 ffmpeg missing", "setup": ["apt-get remove -y -qq ffmpeg; mv /usr/bin/ffmpeg /tmp/ffmpeg.usr; mv /usr/local/bin/ffmpeg /tmp/ffmpeg.local"], "trigger": "ffmpeg -version", "teardown": ["rm -f /usr/bin/ffmpeg; mv /tmp/ffmpeg.usr /usr/bin/ffmpeg; mv /tmp/ffmpeg.local /usr/local/bin/ffmpeg"]},
    {"id": "63 -lGL", "setup": ["apt-get remove -y -qq libgl-dev libgl1-mesa-dev 2>/dev/null; printf 'int main(){return 0;}' > /tmp/gl.c"], "trigger": "gcc /tmp/gl.c -lGL -o /tmp/gl", "teardown": ["rm -f /tmp/gl.c /tmp/gl"]},
    {"id": "66 shutdown in cron script", "setup": ["printf '#!/bin/bash\\nshutdown --help >/dev/null\\n' > /tmp/sd.sh && chmod 755 /tmp/sd.sh"], "trigger": "env -i HOME=/home/tester PATH=/usr/bin:/bin bash /tmp/sd.sh", "apply": False, "teardown": ["rm -f /tmp/sd.sh"]},
    {"id": "69 zramswap-enabler", "trigger": "sudo apt-get install -y zramswap-enabler", "apply": False},
    {"id": "73 python-tabulate", "trigger": "sudo apt-get install -y python-tabulate", "apply": False},
    {"id": "75 _apt sandbox warning", "user": "root", "setup": [DEB.format("coreutils", "/root/demo-tool.deb")], "trigger": "cd /root && apt-get install -y ./demo-tool.deb", "apply": False, "teardown": ["dpkg -r demo-tool >/dev/null 2>&1; rm -f /root/demo-tool.deb"]},
    {"id": "79 linux-alsa-driver-modules", "trigger": "sudo apt-get install -y linux-alsa-driver-modules-3.2.0-24-generic-pae", "apply": False},
    {"id": "99 touch in read-only folder", "setup": ["rm -rf /home/tester/mydir"], "trigger": "cd ~ && mkdir -p mydir && chmod a-w mydir && touch mydir/myfile", "apply": False, "teardown": ["rm -rf /home/tester/mydir"]},
    {"id": "100 cp into /lib/udev", "setup": ["echo x > /tmp/ok_pcscd_hotplug.sh && chmod 644 /tmp/ok_pcscd_hotplug.sh"], "trigger": "cp -f /tmp/ok_pcscd_hotplug.sh /lib/udev", "fill": {"<your command>": "cp -f /tmp/ok_pcscd_hotplug.sh /lib/udev"}, "verify": "test -f /lib/udev/ok_pcscd_hotplug.sh", "teardown": ["rm -f /lib/udev/ok_pcscd_hotplug.sh /tmp/ok_pcscd_hotplug.sh"]},
    {"id": "109 wine32 without i386", "trigger": "sudo apt-get install -y -s wine32", "verify": "sudo apt-get install -y -s wine32", "teardown": ["dpkg --remove-architecture i386 2>/dev/null; apt-get update -qq"]},
    {"id": "112 file in another folder", "setup": ["mkdir -p /home/tester/Downloads && touch /home/tester/Downloads/xampp-linux-x64-1.8.3-0-installer.run && chown -R tester /home/tester/Downloads"], "trigger": "cd ~ && chmod 755 xampp-linux-x64-1.8.3-0-installer.run", "apply": False, "teardown": ["rm -rf /home/tester/Downloads"]},
    {"id": "116 sudo echo to /etc/hostname", "setup": ["cp /etc/hostname /tmp/hostname.bak"], "trigger": "sudo echo vm > /etc/hostname", "fill": {"<value>": "vm"}, "verify": "test \"$(cat /etc/hostname)\" = vm", "teardown": ["cp /tmp/hostname.bak /etc/hostname"]},
    {"id": "119 hostname missing from hosts", "setup": [HOST_LINE_OFF], "trigger": "sudo true", "verify": "! (sudo true 2>&1 | grep -q 'unable to resolve')", "teardown": [HOST_LINE_ON]},
    {"id": "129 hostname missing from hosts (2)", "setup": [HOST_LINE_OFF], "trigger": "sudo true", "verify": "! (sudo true 2>&1 | grep -q 'unable to resolve')", "teardown": [HOST_LINE_ON]},
    {"id": "143 cdrom source (Debian name)", "setup": [CDROM_ON.format("Debian GNU/Linux 10.1.0 _Buster_ - Official amd64 NETINST 20190908-01:07", "buster")], "trigger": "sudo apt-get update", "verify": "sudo apt-get update", "teardown": [CDROM_OFF]},
    {"id": "145 script without ./", "setup": ["mkdir -p /home/tester/scheme && printf '#!/bin/sh\\necho ok\\n' > /home/tester/scheme/sg.ss && chmod 755 /home/tester/scheme/sg.ss && chown -R tester /home/tester/scheme"], "trigger": "cd ~/scheme && env SCHEMEHEAPDIRS=/usr/lib sg.ss", "apply": False, "teardown": ["rm -rf /home/tester/scheme"]},
    {"id": "150 cdrom source (Ubuntu name)", "setup": [CDROM_ON.format("Ubuntu 12.10 _Quantal Quetzal_ - Release i386 (20121017.2)", "quantal")], "trigger": "sudo apt-get update", "verify": "sudo apt-get update", "teardown": [CDROM_OFF]},
    {"id": "154 php pgsql function", "setup": ["apt-get remove -y -qq php8.3-pgsql"], "trigger": "php -r 'pg_escape_string(\"x\");'", "verify": "php -r 'exit(function_exists(\"pg_escape_string\") ? 0 : 1);'", "teardown": ["apt-get install -y -qq php8.3-pgsql >/dev/null"]},
    {"id": "157 copy into /var/www", "setup": ["mkdir -p /var/www && chmod 755 /var/www && echo x > /tmp/index.html && chmod 644 /tmp/index.html"], "trigger": "cp /tmp/index.html /var/www/", "fill": {"<your command>": "cp /tmp/index.html /var/www/"}, "verify": "test -f /var/www/index.html", "teardown": ["rm -rf /var/www /tmp/index.html"]},
    {"id": "161 make install into /usr/local", "trigger": "/bin/mkdir -p /usr/local/include/libxml2/libxml", "fill": {"<your command>": "/bin/mkdir -p /usr/local/include/libxml2/libxml"}, "verify": "test -d /usr/local/include/libxml2/libxml", "teardown": ["rm -rf /usr/local/include/libxml2"]},
    {"id": "162 -t jessie-backports", "trigger": "sudo apt-get install -y -t jessie-backports openjdk-8-jre-headless", "apply": False},
    {"id": "163 broken sudo.conf", "setup": ["cp /etc/sudo.conf /tmp/sudo.conf.bak 2>/dev/null || touch /tmp/sudo.conf.bak; echo 'Plugin python_policy python_plugin.so ModulePath=/usr/share/sudo_python/example_policy_plugin.py ClassName=SudoPolicyPlugin' >> /etc/sudo.conf"], "trigger": "sudo true", "apply": False, "teardown": ["cp /tmp/sudo.conf.bak /etc/sudo.conf"]},
    {"id": "165 awk virtual package", "trigger": "sudo apt-get install -y awk", "apply": False},
    {"id": "171 apt without sudo", "trigger": "apt-get install -y language-pack-uk", "fill": {"<your apt command>": "apt-get install -y -s language-pack-uk"}, "verify": "sudo apt-get install -y -s language-pack-uk"},
    {"id": "172 copy to /", "setup": ["echo x > /tmp/bar.txt && chmod 644 /tmp/bar.txt"], "trigger": "cp /tmp/bar.txt /bar.txt", "fill": {"<your command>": "cp /tmp/bar.txt /bar.txt"}, "verify": "test -f /bar.txt", "teardown": ["rm -f /bar.txt /tmp/bar.txt"]},
    {"id": "175 gcc missing in make", "setup": ["printf 'int main(){return 0;}' > /tmp/a.c && printf 'all:\\n\\tgcc -o /tmp/a /tmp/a.c\\n' > /tmp/Makefile.demo && apt-get remove -y -qq gcc"], "trigger": "make -f /tmp/Makefile.demo", "teardown": ["apt-get install -y -qq gcc >/dev/null; rm -f /tmp/a.c /tmp/a /tmp/Makefile.demo"]},
    {"id": "181 dpkg -i missing dependency", "setup": [DEB.format("cowsay", "/tmp/demo-tool.deb") + " && chmod 644 /tmp/demo-tool.deb", "apt-get remove -y -qq cowsay 2>/dev/null; true"], "trigger": "sudo dpkg -i /tmp/demo-tool.deb", "verify": "dpkg -s demo-tool | grep -q 'Status: install ok installed'", "teardown": ["dpkg -r demo-tool >/dev/null 2>&1; apt-get remove -y -qq cowsay; apt-get autoremove -y -qq; rm -f /tmp/demo-tool.deb"]},
    {"id": "186 sudo phpunit", "setup": ["mkdir -p /home/tester/pear/bin && printf '#!/bin/sh\\necho PHPUnit 9\\n' > /home/tester/pear/bin/phpunit && chmod 755 /home/tester/pear/bin/phpunit && chown -R tester /home/tester/pear"], "trigger": "export PATH=$PATH:$HOME/pear/bin; sudo phpunit --version", "apply": False, "teardown": ["rm -rf /home/tester/pear"]},
    {"id": "190 sudo with alias", "trigger": "shopt -s expand_aliases; alias rapt-get='apt-get -qq'\nsudo rapt-get update", "apply": False},
    {"id": "128 dpkg lock held by apt", "setup": ["cp /tmp/holdlock /tmp/apt-get && (nohup /tmp/apt-get >/dev/null 2>&1 &) && sleep 1"], "trigger": "sudo apt-get install -y htop", "apply": False, "teardown": ["pkill -f '/tmp/apt-get' ; rm -f /tmp/apt-get"]},
]

if __name__ == "__main__":
    chosen = sys.argv[1:]
    results = []
    for scenario in SCENARIOS:
        if chosen and not any(scenario["id"].startswith(c + " ") for c in chosen):
            continue
        outcome = run_scenario(scenario)
        results.append(outcome)
        rule = outcome["rule"]
        label = "NO RULE" if rule is None else (rule["rule"] + ("" if rule["confident"] else " (hint)"))
        print("=" * 70)
        print(outcome["id"], "|", label, "| verified:", outcome["verified"])
        print("  error:", outcome["error"].replace("\n", " ")[-220:])
        if rule:
            print("  says:", rule["explanation"][:200])
            print("  fix:", " ; ".join(rule["commands"]))
        if outcome.get("unfilled"):
            print("  unfilled placeholder:", outcome["unfilled"])
        if outcome.get("after") and not outcome["verified"]:
            print("  after:", outcome["after"].replace("\n", " ")[-160:])
        sys.stdout.flush()
    json.dump(results, open("/home/claude/exp/repro_final_results" + ("_rerun" if chosen else "") + ".json", "w"), indent=1)
