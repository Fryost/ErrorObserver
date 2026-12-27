"""Reproduce real errors on this Ubuntu 24.04 system and check ErrorObserver's fixes by running them.

Each scenario: set up a broken state (as root), trigger the error (as the user),
run ErrorObserver on the real output (as the user, with system checks), apply the
suggested commands, rerun a verification command, and undo the setup.
"""
import json
import subprocess
import sys

TOOL = "ERROROBSERVER_HOME=/opt/eo /opt/eo/bin/errorobserver"


def sh(command, user="root", timeout=600):
    if user == "root":
        full = ["bash", "-c", command]
    else:
        home = "/home/" + user
        clean = ["env", "-i", "HOME=" + home, "USER=" + user, "LOGNAME=" + user, "SHELL=/bin/bash", "LANG=C.UTF-8",
                 "PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/usr/games:/usr/local/games:/snap/bin"]
        full = ["runuser", "-u", user, "--"] + clean + ["bash", "-c", "cd ~ && " + command]
    result = subprocess.run(full, capture_output=True, text=True, timeout=timeout)
    return result.returncode, (result.stdout + result.stderr).strip()


def diagnose(output, user):
    with open("/tmp/repro_error.txt", "w") as handle:
        handle.write(output)
    subprocess.run(["chmod", "644", "/tmp/repro_error.txt"])
    code, text = sh(TOOL + " --json < /tmp/repro_error.txt", user)
    for line in reversed(text.splitlines()):
        if line.startswith("{"):
            return json.loads(line).get("rule")
    return None


def run_scenario(scenario):
    user = scenario.get("user", "tester")
    for command in scenario.get("setup", []):
        sh(command)
    code, output = sh(scenario["trigger"], user)
    rule = diagnose(output, user)
    result = {"id": scenario["id"], "error": output[-300:], "rule": rule, "verified": None}
    try:
        if rule is not None and rule["confident"] and scenario.get("apply", True):
            for command in rule["commands"]:
                for placeholder, value in scenario.get("fill", {}).items():
                    command = command.replace(placeholder, value)
                if "<" in command and ">" in command:
                    result["unfilled"] = command
                    continue
                command = command.replace("sudo apt install ", "sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -q ")
                sh(command, user)
            for placeholder, value in scenario.get("fill", {}).items():
                scenario["verify"] = scenario.get("verify", scenario["trigger"]).replace(placeholder, value)
            verify = scenario.get("verify", scenario["trigger"])
            code, after = sh(verify, user)
            result["verified"] = code == 0
            result["after"] = after[-200:]
    finally:
        for command in scenario.get("teardown", []):
            sh(command)
    return result


UNIVERSE_OFF = "sed -i 's/^Components:.*/Components: main restricted/' /etc/apt/sources.list.d/ubuntu.sources && apt-get update -qq"
UNIVERSE_ON = "sed -i 's/^Components:.*/Components: main universe restricted multiverse/' /etc/apt/sources.list.d/ubuntu.sources && apt-get update -qq"

SCENARIOS = [
    {"id": "3 bcm43xx-fwcutter", "trigger": "sudo apt-get install -y bcm43xx-fwcutter", "apply": False},
    {"id": "7 php mysqli", "setup": ["apt-get remove -y -qq php8.3-mysql"], "trigger": "php -r 'new mysqli();'", "verify": "php -r 'echo class_exists(\"mysqli\") ? 0 : exit(1);'", "teardown": ["apt-get install -y -qq php8.3-mysql"]},
    {"id": "16 mysql-workbench", "trigger": "sudo apt-get install -y mysql-workbench", "apply": False},
    {"id": "27 vlc-plugin-libde265", "trigger": "sudo apt-get install -y vlc-plugin-libde265", "apply": False},
    {"id": "57 libsapi", "trigger": "sudo apt-get install -y libsapi", "apply": False},
    {"id": "60 pipenv", "setup": ["apt-get remove -y -qq pipenv"], "trigger": "pipenv --version", "teardown": ["apt-get remove -y -qq pipenv"]},
    {"id": "61 xdman remove", "trigger": "sudo apt-get remove -y xdman", "apply": False},
    {"id": "62 universe off, dependency", "setup": [UNIVERSE_OFF], "trigger": "sudo apt-get install -y -s kodi", "verify": "sudo apt-get install -y -s kodi", "teardown": [UNIVERSE_ON]},
    {"id": "66 mysql", "trigger": "sudo apt-get install -y mysql", "apply": False},
    {"id": "70 sendmail in script", "setup": ["printf '#!/bin/bash\\necho hi | sendmail root\\n' > /tmp/mailer.sh && chmod 755 /tmp/mailer.sh", "apt-get remove -y -qq sendmail-bin postfix 2>/dev/null; true"], "trigger": "/tmp/mailer.sh", "verify": "command -v sendmail", "teardown": ["apt-get remove -y -qq sendmail-bin sendmail postfix 2>/dev/null; apt-get autoremove -y -qq; rm -f /tmp/mailer.sh"]},
    {"id": "71 gcc-5", "trigger": "gcc-5 --version", "teardown": ["rm -f /usr/local/bin/gcc-5"]},
    {"id": "75 libfuture-perl, universe off", "setup": [UNIVERSE_OFF], "trigger": "sudo apt-get install -y -s libfuture-perl", "verify": "sudo apt-get install -y -s libfuture-perl", "teardown": [UNIVERSE_ON]},
    {"id": "85 -lcv", "setup": ["printf 'int main(){return 0;}' > /tmp/cv.c"], "trigger": "gcc /tmp/cv.c -lcv -o /tmp/cv", "verify": "gcc /tmp/cv.c $(pkg-config --libs opencv4) -o /tmp/cv", "teardown": ["apt-get remove -y -qq libopencv-dev; apt-get autoremove -y -qq"]},
    {"id": "86 mysql-server, no lists", "setup": ["rm -rf /var/lib/apt/lists/* && mkdir -p /var/lib/apt/lists/partial"], "trigger": "sudo apt-get install -y -s mysql-server", "verify": "sudo apt-get install -y -s mysql-server", "teardown": ["apt-get update -qq"]},
    {"id": "92 du glob", "setup": ["mkdir -p /var/lib/secretdata/a && chmod 700 /var/lib/secretdata"], "trigger": "du -sh /var/lib/secretdata/*", "fill": {"<your command>": "du -sh"}, "verify": "sudo sh -c 'du -sh /var/lib/secretdata/*'", "teardown": ["rm -rf /var/lib/secretdata"]},
    {"id": "99 apt proxy unreachable", "setup": ["echo 'Acquire::http::Proxy \"http://192.168.0.2:3128\";' > /etc/apt/apt.conf.d/99proxy"], "trigger": "sudo timeout 60 apt-get update", "verify": "sudo timeout 120 apt-get update", "teardown": ["rm -f /etc/apt/apt.conf.d/99proxy"]},
    {"id": "101 cdrom source", "setup": ["cp /etc/apt/sources.list /tmp/sources.list.bak 2>/dev/null; echo 'deb cdrom:[Ubuntu 24.04 LTS _Noble Numbat_]/ noble main restricted' >> /etc/apt/sources.list"], "trigger": "sudo apt-get update", "verify": "sudo apt-get update", "teardown": ["cp /tmp/sources.list.bak /etc/apt/sources.list 2>/dev/null || sed -i '/cdrom:/d' /etc/apt/sources.list"]},
    {"id": "113 broken apt.conf", "setup": ["echo 'DPkg::Pre-Install-Pkgs {\"/usr/sbin/dpkg-preconfigure --apt' > /etc/apt/apt.conf.d/70debconf-broken"], "trigger": "sudo apt-get install -y -s htop", "apply": False, "teardown": ["rm -f /etc/apt/apt.conf.d/70debconf-broken"]},
    {"id": "118 relative path", "trigger": "cd ~ && cat etc/apt/sources.list", "fill": {"<your command with /etc/apt/sources.list>": "cat /etc/apt/sources.list"}, "verify": "cat /etc/apt/sources.list"},
    {"id": "119 sudo redirect", "trigger": "sudo echo 3 > /etc/repro_test", "fill": {"<value>": "3"}, "verify": "test \"$(cat /etc/repro_test)\" = 3", "teardown": ["rm -f /etc/repro_test"]},
    {"id": "123 rsync not writable", "setup": ["mkdir -p /srv/www && chmod 755 /srv/www && chown root:root /srv/www", "mkdir -p /home/tester/site/a && chown -R tester /home/tester/site"], "trigger": "rsync -a /home/tester/site/ /srv/www/site/", "fill": {"<your command>": "rsync -a /home/tester/site/ /srv/www/site/"}, "verify": "test -d /srv/www/site/a", "teardown": ["rm -rf /srv/www /home/tester/site"]},
    {"id": "124 dukto", "trigger": "sudo apt-get install -y dukto", "apply": False},
    {"id": "126 screenlets", "trigger": "sudo apt-get install -y screenlets", "apply": False},
    {"id": "128 pgadmin4", "trigger": "sudo apt-get install -y pgadmin4", "apply": False},
    {"id": "142 php8.0-mbstring", "trigger": "sudo apt-get install -y php8.0-mbstring", "apply": False},
    {"id": "143 hdf5.h", "setup": ["printf '#include <hdf5.h>\\nint main(){return 0;}' > /tmp/h.c", "apt-get remove -y -qq libhdf5-dev 2>/dev/null; true"], "trigger": "gcc -c /tmp/h.c -o /tmp/h.o", "fill": {"<your compile command>": "gcc -c /tmp/h.c -o /tmp/h.o"}, "verify": "gcc -c /tmp/h.c -o /tmp/h.o", "teardown": ["apt-get remove -y -qq libhdf5-dev; apt-get autoremove -y -qq"]},
    {"id": "144 grive-tools", "trigger": "sudo apt-get install -y grive-tools", "apply": False},
    {"id": "148 cp unreadable", "setup": ["mkdir -p /media/usb0/.lang && echo x > /media/usb0/.lang/file.ext && chmod 600 /media/usb0/.lang/file.ext && chmod 755 /media/usb0 /media/usb0/.lang"], "trigger": "cp /media/usb0/.lang/file.ext /home/tester/", "fill": {"<your command>": "cp /media/usb0/.lang/file.ext /home/tester/"}, "verify": "test -f /home/tester/file.ext", "teardown": ["rm -rf /media/usb0 /home/tester/file.ext"]},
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
        print("  error:", outcome["error"].replace("\n", " ")[-200:])
        if rule:
            print("  says:", rule["explanation"][:160])
            print("  fix:", " ; ".join(rule["commands"]))
        if outcome.get("unfilled"):
            print("  unfilled placeholder:", outcome["unfilled"])
        if outcome.get("after") and not outcome["verified"]:
            print("  after:", outcome["after"].replace("\n", " ")[-160:])
        sys.stdout.flush()
    with open("/home/claude/exp/repro_results.json", "w") as handle:
        json.dump(results, handle, indent=1)
