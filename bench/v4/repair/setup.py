#!/usr/bin/env python3
"""A fresh machine: one repository, its dependencies, its corrections, the measure.

    REPAIR_ENV=<empty folder> setup.py <repo of repos.json> <the program `fix`>

The network is only used here, to fetch; `measure.py` runs the tests of the
repository in a container without it.
"""
import os, pathlib, shutil, subprocess, sys

import measure

HERE = pathlib.Path(__file__).parent
IMAGES = {
    "sci-repair-c": "FROM node:22-bookworm\nRUN apt-get update -qq && apt-get install -y -qq --no-install-recommends cmake ninja-build libgtest-dev libgmock-dev uuid-dev\n",
    "sci-repair-rust": "FROM rust:1-bookworm\n",
    "sci-repair-rust-desk": "FROM rust:1-bookworm\nRUN apt-get update -qq && apt-get install -y -qq --no-install-recommends pkg-config cmake clang libasound2-dev libudev-dev libssl-dev libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev protobuf-compiler\n",
    "sci-repair-python": "FROM python:3.13\nRUN pip install -q pytest pytest-timeout pytest-xprocess cryptography sshtunnel watchdog ephemeral-port-reserve markupsafe email-validator babel pgcli legacy-cgi simplejson\n",
}


def run(*cmd, **more):
    subprocess.run([str(c) for c in cmd], check=True, **more)


def main(repo, program):
    env, conf = measure.ENV, measure.REPOS[repo]
    at = env / "work" / repo
    for d in ("deps", "go", "rust", "ruby", "nuget", "php", "fix"):
        (env / d).mkdir(parents=True, exist_ok=True)
    at.mkdir(parents=True)
    name = repo.removeprefix("php_").replace("__", "/", 1)
    # Not the archive: it leaves out what .gitattributes says, often the tests.
    git = ["git", "-C", at]
    run(*git, "init", "-q")
    run(*git, "fetch", "-q", "--depth", "1", f"https://github.com/{name}", conf["commit"])
    run(*git, "checkout", "-q", "FETCH_HEAD")
    shutil.rmtree(at / ".git")
    if "patch" in conf:
        run("sh", "-c", conf["patch"], cwd=at)

    # Before the dependencies are there: they are not the project's own code.
    if measure.MOST:
        fixed = env / "fix" / repo
        run("cp", "-r", at, env / "copy")
        fixed.mkdir()
        with open(fixed / "each.log", "w") as log:
            run(program, "each", env / "copy", fixed / "each", stdout=log)
        # What `sci fix --apply` writes, then `sci fix --apply --all`.
        for how in ("all", "every"):
            run("cp", "-r", env / "copy", env / "again")
            if subprocess.run(["timeout", "400", program, how, env / "again", fixed / how]).returncode:
                shutil.rmtree(fixed / how, ignore_errors=True)
            shutil.rmtree(env / "again")
        shutil.rmtree(env / "copy")

    if conf["image"] in IMAGES:
        run("docker", "build", "-q", "-t", conf["image"], "-", input=IMAGES[conf["image"]].encode())
    image, fetch = conf["image"], conf.get("fetch")
    if fetch == "composer":
        image, fetch = "composer:2", "COMPOSER_NO_AUDIT=1 COMPOSER_NO_SECURITY_BLOCKING=1 composer install --no-scripts --no-plugins --no-interaction --ignore-platform-reqs --prefer-dist -q" + (" --no-dev" if ".phar" in conf["test"] else "")
        for major in (10, 11):
            run("curl", "-sSfL", "-o", env / f"php/phpunit{major}.phar", f"https://phar.phpunit.de/phpunit-{major}.phar")
    elif fetch == "bundle":
        shutil.copytree(HERE / "ruby", env / "ruby/set", dirs_exist_ok=True)
        image, fetch = "ruby:3.4", "cd /deps/ruby/set && BUNDLE_PATH=/deps/ruby/gems bundle install -j4"
    if fetch:
        mounts = [x for v in conf.get("mounts", []) if v != "go:/deps" for x in ("-v", f"{env}/{v}")]
        run("docker", "run", "--rm", "--user", "0", "-e", "HOME=/tmp", *mounts, "-v", f"{env}/go:/deps/go", "-v", f"{at}:/w", "-w", "/w",
            "--entrypoint", "sh", image, "-c", fetch)
        run("sudo", "chown", "-R", str(os.getuid()), env)
    measure.measure(repo)


if __name__ == "__main__":
    main(*sys.argv[1:])
