#!/usr/bin/env python3
"""Signatures of Ruby's core, standard library and common gems.

    python3 packs/ruby.py [destination] [--writer target/…/examples/gem_rbs]

Sources, all fetched at the versions pinned below:
  ruby/rbs                 core/ and stdlib/    Ruby licence or BSD-2-Clause
  ruby/gem_rbs_collection  gems/                MIT
  index.rubygems.org       which gem needs which (facts, no text)
  rubygems.org/downloads   gems of UNDESCRIBED: signatures deduced from their
                           sources by `gem_rbs`, no code kept; licences below
                           gems of SIGNED: the signatures they carry in sig/
  packs/ruby/*.rbs         ours: what the above leave out

The result is one tree of .rbs without comments: core/, stdlib/<library>/,
gems/<gem>/ and gems/DEPS. A gem is read only by projects that depend on it.
"""
import argparse
import concurrent.futures
import io
import functools
import re
import shutil
import subprocess
import tarfile
import tempfile
import urllib.request
from pathlib import Path

RBS = "https://codeload.github.com/ruby/rbs/tar.gz/refs/tags/v4.4.0"
GEMS = ("https://codeload.github.com/ruby/gem_rbs_collection/tar.gz/"
        "68694cc7f7d46822432e4516d1fa6119a51115b4")
INDEX = "https://index.rubygems.org/info/"
DOWNLOADS = "https://rubygems.org/downloads/"
# Gems that carry their signatures. All Apache-2.0.
SIGNED = dict(line.split() for line in """
aws-sdk-autoscaling 1.185.0
aws-sdk-cloudformation 1.181.0
aws-sdk-cloudwatch 1.167.0
aws-sdk-core 3.278.1
aws-sdk-dynamodb 1.191.0
aws-sdk-ec2 1.684.0
aws-sdk-iam 1.174.0
aws-sdk-kms 1.149.0
aws-sdk-lambda 1.223.0
aws-sdk-route53 1.159.0
aws-sdk-s3 1.250.0
aws-sdk-secretsmanager 1.153.0
aws-sdk-sesv2 1.131.0
aws-sdk-sns 1.137.0
aws-sdk-sqs 1.135.0
aws-sdk-ssm 1.241.0
httpx 1.10.0
""".strip().splitlines())
# Gems without published signatures, their version and licence.
UNDESCRIBED = {gem: (release, licence) for gem, release, licence in (line.split() for line in """
airbrake 13.0.5 MIT
aruba 3.0.1 MIT
asciidoctor 2.0.26 MIT
beaker 7.10.0 Apache-2.0
beaker-puppet 4.4.4 Apache-2.0
beaker-rspec 9.1.0 Apache-2.0
berkshelf 8.1.31 Apache-2.0
bundler 4.1.4 MIT
bunny 3.6.0 MIT
byebug 13.0.0 BSD-2-Clause
capistrano 3.20.1 MIT
capybara 3.40.0 MIT
celluloid 0.18.0 MIT
chef 19.4.46 Apache-2.0
chef-utils 19.4.46 Apache-2.0
chefspec 9.3.8 MIT
clamp 1.5.2 MIT
clearance 2.12.0 MIT
cocoapods-core 1.17.0 MIT
commander 6.0.0 MIT
cucumber 12.0.1 MIT
database_cleaner 2.1.0 MIT
draper 4.0.6 MIT
dry-monads 1.11.1 MIT
dry-schema 1.17.0 MIT
dry-struct 1.8.1 MIT
dry-types 1.9.2 MIT
dry-validation 1.12.0 MIT
elasticsearch 9.6.0 Apache-2.0
elasticsearch-model 8.0.1 Apache-2.0
fakefs 3.4.0 MIT
ffaker 2.27.0 MIT
fluentd 1.20.1 Apache-2.0
foreman 0.90.0 MIT
git 6.1.1 MIT
grape 4.3.1 MIT
grape-entity 1.1.0 MIT
guard 2.21.0 MIT
gyoku 1.4.0 MIT
haml 7.5.2 MIT
hocon 1.4.0 Apache-2.0
httpi 4.1.0 MIT
inherited_resources 2.1.0 MIT
jekyll 4.4.1 MIT
jsonapi-serializer 2.2.0 Apache-2.0
logstash-devutils 2.6.3-java Apache-2.0
mechanize 2.14.4 MIT
minitest-reporters 1.8.0 MIT
mixlib-cli 2.1.8 Apache-2.0
mixlib-config 3.0.27 Apache-2.0
mixlib-log 3.2.3 Apache-2.0
mixlib-shellout 3.4.10 Apache-2.0
mongo 2.26.2 Apache-2.0
mongoid 9.1.3 MIT
mustache 1.1.3 MIT
net-scp 4.2.2 MIT
net-sftp 4.2.1 MIT
nori 2.9.1 MIT
ohai 19.1.53 Apache-2.0
optimist 3.2.1 MIT
pry 0.16.1 MIT
pry-byebug 3.12.0 MIT
puppet 8.10.0 Apache-2.0
puppetlabs_spec_helper 9.0.1 Apache-2.0
rails-controller-testing 1.0.5 MIT
resque 3.3.1 MIT
roda 3.111.0 MIT
rollbar 3.8.0 MIT
rotp 6.4.0 MIT
rspec-collection_matchers 1.2.1 MIT
rspec-core 3.13.7 MIT
rspec-expectations 3.13.6 MIT
rspec-html-matchers 0.10.0 MIT
rspec-its 2.0.0 MIT
rspec-mocks 3.13.9 MIT
rspec-puppet 6.0.1 MIT
rspec-rails 8.1.2 MIT
rspec-retry 0.6.2 MIT
rspec-support 3.13.8 MIT
rspec_junit_formatter 0.8.0 MIT
rufus-scheduler 3.9.2 MIT
sass 3.7.4 MIT
savon 2.18.1 MIT
searchkick 6.2.0 MIT
selenium-webdriver 4.55.0 Apache-2.0
semantic_logger 6.0.0 Apache-2.0
sequel 5.111.1 MIT
serverspec 2.43.0 MIT
shoulda-context 2.0.0 MIT
shoulda-matchers 8.0.1 MIT
slim 5.2.2 MIT
specinfra 2.95.2 MIT
sshkit 1.25.1 MIT
statsd-instrument 4.2.1 MIT
sucker_punch 3.3.0 MIT
test-kitchen 4.3.0 Apache-2.0
test-unit 3.8.0 Ruby
tins 1.63.0 MIT
toxiproxy 2.0.2 MIT
tty-prompt 0.23.1 MIT
virtus 2.0.0 MIT
whenever 1.1.4 MIT
xcodeproj 1.28.1 MIT
""".split("\n") if line)}
# Gems whose published signatures leave most of their methods out: the rest is deduced.
PARTLY = {
    **{gem: ("8.1.4.1", "MIT") for gem in (
        "activesupport", "activemodel", "activerecord", "actionview", "actionpack", "actionmailer",
        "activejob", "actioncable", "activestorage", "railties")},
    "minitest": ("5.25.5", "MIT"),
    "webmock": ("6.0.0", "MIT"),
    "mocha": ("4.0.0", "MIT"),
    "factory_bot": ("6.7.0", "MIT"),
    "rack-test": ("2.3.0", "MIT"),
    "globalid": ("1.5.0", "MIT"),
    **{gem: (release, licence) for gem, release, licence in (line.split() for line in """
aasm 6.0.0 MIT
acts-as-taggable-on 13.0.0 MIT
addressable 2.10.0 Apache-2.0
bullet 8.3.1 MIT
cancancan 3.7.1 MIT
carrierwave 3.1.5 MIT
concurrent-ruby 1.3.8 MIT
connection_pool 3.0.3 MIT
dalli 5.6.0 MIT
devise 5.0.4 MIT
doorkeeper 5.9.10 MIT
dotenv 3.2.0 MIT
excon 1.24.0 MIT
factory_bot_rails 6.5.1 MIT
faraday 2.17.0 MIT
flipper 1.5.1 MIT
friendly_id 5.7.0 MIT
good_job 4.24.3 MIT
graphql 2.6.17 MIT
http 6.0.7 MIT
httparty 0.25.1 MIT
i18n 1.15.2 MIT
jbuilder 2.15.1 MIT
jwt 3.5.0 MIT
kaminari-core 1.3.3 MIT
kramdown 2.6.1 MIT
liquid 5.14.1 MIT
mail 2.9.1 MIT
mime-types 3.7.1 MIT
money 7.2.0 MIT
mysql2 0.5.7 MIT
net-ssh 8.3.1 MIT
nokogiri 1.19.8 MIT
octokit 10.0.0 MIT
omniauth 2.4.3 MIT
paper_trail 17.0.1 MIT
parallel 2.3.0 MIT
pg 1.7.1 BSD-2-Clause
phlex 3.1.0 MIT
phlex-rails 3.1.0 MIT
puma 8.2.1 BSD-3-Clause
pundit 2.5.2 MIT
rack 3.2.9 MIT
rack-attack 6.8.0 MIT
ransack 6.1.3 MIT
redis 6.1.1 MIT
rest-client 2.1.0 MIT
rubyzip 3.9.0 BSD-2-Clause
sentry-ruby 7.3.0 MIT
simplecov 1.4.0 MIT
sinatra 4.2.2 MIT
thor 1.5.0 MIT
tilt 2.10.0 MIT
timecop 0.9.12 MIT
tzinfo 2.0.6 MIT
view_component 4.25.0 MIT
warden 1.2.9 MIT
webauthn 3.5.2 MIT
will_paginate 4.0.1 MIT
zeitwerk 2.8.3 MIT
""".strip().splitlines())},
}
OURS = Path(__file__).resolve().parent / "ruby"


def fetch(url: str) -> bytes:
    request = urllib.request.Request(url, headers={"User-Agent": "Mozilla/5.0 (compatible; pack-builder)"})
    with urllib.request.urlopen(request, timeout=120) as response:
        return response.read()


COMMENT = re.compile(r'("(?:\\.|[^"\\])*")|(?:^|(?<=\s))#(?![{]).*$')


def bare(text: str) -> str:
    """Without comments and blank lines; `#` inside a string or a symbol stays."""
    out = []
    for line in text.splitlines():
        line = COMMENT.sub(lambda m: m[1] or "", line).rstrip()
        if line:
            out.append(line)
    return "\n".join(out) + "\n"


def version(name: str):
    return [int(n) for n in re.findall(r"\d+", name)]


def files(archive: bytes):
    with tarfile.open(fileobj=io.BytesIO(archive), mode="r:gz") as tar:
        for member in tar:
            if member.isfile() and member.name.endswith(".rbs"):
                yield member.name.split("/")[1:], tar.extractfile(member).read().decode("utf-8", "replace")


@functools.cache
def needs(gem: str) -> tuple[str, list[str]]:
    try:
        lines = fetch(INDEX + gem).decode().splitlines()
    except OSError:
        return gem, []
    # `8.1.0 actioncable:= 8.1.0,…|checksum:…`: the last stable version speaks.
    for line in reversed(lines):
        head = line.split(" ", 1)
        if len(head) == 2 and re.fullmatch(r"[\d.]+", head[0]):
            asked = head[1].split("|")[0]
            return gem, sorted({d.split(":")[0].strip() for d in asked.split(",") if ":" in d})
    return gem, []


def around(gem: str) -> list[str]:
    """A gem and all it needs, itself last."""
    out: list[str] = []

    def visit(name: str):
        if name not in out:
            out.append(name)
            for other in needs(name)[1]:
                visit(other)

    visit(gem)
    return out[::-1]


def content(gem: str, release: str) -> tarfile.TarFile:
    outer = tarfile.open(fileobj=io.BytesIO(fetch(f"{DOWNLOADS}{gem}-{release}.gem")))
    return tarfile.open(fileobj=outer.extractfile("data.tar.gz"), mode="r:gz")


def deduced(gem: str, release: str, root: Path, writer: str) -> str:
    """Signatures of a gem, written from its sources: what is described already is left out."""
    inner = content(gem, release)
    with tempfile.TemporaryDirectory() as place:
        for member in inner:
            parts = Path(member.name).parts
            if member.isfile() and parts[0] in ("lib", "app") and ".." not in parts and parts[-1].endswith(".rb"):
                target = Path(place).joinpath(*parts)
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(inner.extractfile(member).read())
        libs = [root / "core", root / "stdlib", *(root / "gems" / g for g in around(gem))]
        command = [writer, *(x for lib in libs if lib.exists() for x in ("--lib", str(lib))), place]
        return subprocess.run(command, check=True, capture_output=True, text=True).stdout


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("root", nargs="?", type=Path, default=Path("target/declarations/ruby"))
    parser.add_argument("--writer", help="the gem_rbs example, for the gems nobody described")
    options = parser.parse_args()
    root = options.root
    if root.exists():
        shutil.rmtree(root)

    def write(path: str, text: str):
        target = root / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(bare(text))

    for path, text in files(fetch(RBS)):
        if path[0] == "core":
            write("/".join(path), text)
        elif path[0] == "stdlib":
            # stdlib/<library>/<version>/…; minitest is a gem like another.
            place = "gems" if path[1] == "minitest" else "stdlib"
            write("/".join([place, path[1], *path[3:]]), text)

    found = {}
    for path, text in files(fetch(GEMS)):
        if path[0] == "gems" and len(path) > 3 and not path[3].startswith("_"):
            found.setdefault(path[1], {}).setdefault(path[2], []).append((path[3:], text))
    for gem, versions in found.items():
        if gem == "minitest" or (root / "stdlib" / gem).exists():
            continue
        for path, text in versions[max(versions, key=version)]:
            write("/".join(["gems", gem, *path]), text)

    rows = [("rbs", RBS.rsplit("/", 1)[1], "BSD-2-Clause OR Ruby", RBS), ("gem_rbs_collection", GEMS.rsplit("/", 1)[1], "MIT", GEMS)]
    credit = lambda gem, release, licence: rows.append((gem, release, licence, f"{DOWNLOADS}{gem}-{release}.gem"))
    for gem, release in SIGNED.items():
        credit(gem, release, "Apache-2.0")
        inner = content(gem, release)
        for member in inner:
            parts = Path(member.name).parts
            if member.isfile() and parts[0] == "sig" and ".." not in parts and parts[-1].endswith(".rbs"):
                text = inner.extractfile(member).read().decode("utf-8", "replace")
                write("/".join(["gems", gem, *parts[1:]]), text)

    if options.writer:
        todo = {**PARTLY, **UNDESCRIBED}
        while todo:
            # What a gem builds on comes first; a circle starts anywhere.
            free = [g for g in todo if not any(o in todo for o in around(g)[:-1])] or [next(iter(todo))]
            for gem in free:
                release, licence = todo.pop(gem)
                try:
                    text = deduced(gem, release, root, options.writer)
                except (subprocess.CalledProcessError, OSError, KeyError) as error:
                    print(gem, release, "left out:", error)
                    continue
                write(f"gems/{gem}/deduced.rbs", text)
                credit(gem, release, licence)
                print(gem, release, len(text) >> 10, "KiB", flush=True)

    for file in sorted(OURS.rglob("*.rbs")) if OURS.exists() else []:
        path = file.relative_to(OURS)
        # Sorted last: what we say of a method is read before the rest.
        write(str(path.parent / f"zz_{path.name}"), file.read_text())

    gems = sorted(p.name for p in (root / "gems").iterdir())
    extra = ["rails", "rspec", "shoulda", "minitest-reporters", "chef", "chefspec"]
    with concurrent.futures.ThreadPoolExecutor(8) as pool:
        asked = dict(pool.map(needs, sorted({*gems, *extra})))
    (root / "gems" / "DEPS").write_text("".join(f"{g}: {' '.join(d)}\n" for g, d in sorted(asked.items()) if d))
    (root / "SOURCES.tsv").write_text("".join("\t".join(row) + "\n" for row in rows))
    print(f"{len(gems)} gems, {sum(f.stat().st_size for f in root.rglob('*.rbs')) >> 10} KiB")


if __name__ == "__main__":
    main()
