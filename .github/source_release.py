"""Publish an immutable source prerelease from an authorized main workflow."""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import time
import tomllib

APP = "KamiruCho"


def log(message):
    print(f"[{int(time.time())}] {message}", flush=True)


def read(*args):
    return subprocess.check_output(args, text=True).strip()


def git(*args):
    return read("git", *args)


def require(ok, message):
    if not ok:
        raise SystemExit(message)


def summary(revision):
    lines = git("log", "-1", "--format=%B", revision).splitlines()
    if lines and lines[0].startswith("Merge pull request "):
        lines = lines[1:]
    return next((line.strip() for line in lines if line.strip()), "Update the source checkout.")


def version_at(revision):
    data = tomllib.loads(git("show", f"{revision}:Cargo.toml"))
    version = data["package"]["version"]
    require(re.fullmatch(r"\d+\.\d+\.\d+(?:-[A-Za-z0-9.-]+)?", version), "Check the Cargo version.")
    return version


def release_revision(start):
    version = version_at(start)
    tag = f"v{version}"
    # Older launchers look up the archive by Cargo version alone.
    if not git("tag", "-l", tag) or git("rev-parse", f"refs/tags/{tag}^{{commit}}") == start:
        return start
    dev = re.fullmatch(r"(\d+\.\d+\.\d+-dev\.)(\d+)", version)
    require(dev, f"Choose a new version. {tag} already belongs to another commit.")
    new = dev[1] + str(int(dev[2]) + 1)
    # A retry can start from the original merge after this job advanced main.
    if git("rev-parse", "origin/main") != start:
        child = git("rev-list", "--first-parent", "--reverse", f"{start}..origin/main").splitlines()[0]
        require(git("rev-parse", f"{child}^") == start and version_at(child) == new
                and git("log", "-1", "--format=%s", child) == f"Set KamiruCho version {new}"
                and set(git("diff", "--name-only", start, child).splitlines()) == {"Cargo.toml", "Cargo.lock"},
                "A newer merge is on main. Leave it unchanged.")
        log(f"CHECK OUT the version commit {child} for the retry")
        git("checkout", "-q", "--detach", child)
        return child
    require(not git("tag", "-l", f"v{new}"), f"Version {new} already has a tag.")
    require(not git("status", "--porcelain"), "Use a clean release checkout.")
    for filename in ("Cargo.toml", "Cargo.lock"):
        path = Path(filename).resolve()
        log(f"READ {path}")
        text = path.read_text()
        old = f'name = "kamirucho"\nversion = "{version}"'
        require(text.count(old) == 1, f"Check the kamirucho version in {path}")
        log(f"WRITE {new} in {path}")
        path.write_text(text.replace(old, f'name = "kamirucho"\nversion = "{new}"'))
    log(f"COMMIT Set KamiruCho version {new} in {Path.cwd()}")
    git("-c", "user.name=github-actions[bot]", "-c",
        "user.email=41898282+github-actions[bot]@users.noreply.github.com",
        "commit", "-m", f"Set KamiruCho version {new}", "--", "Cargo.toml", "Cargo.lock")
    return git("rev-parse", "HEAD")


def main():
    repo = f"effishen/{APP}"
    start = os.environ["REVISION"]
    require(os.environ["GITHUB_REPOSITORY"] == repo and os.environ["GITHUB_REF"] == "refs/heads/main"
            and re.fullmatch("[a-f0-9]{40}", start) and git("rev-parse", "HEAD") == start,
            "Only publish the selected main revision.")
    log(f"READ {Path.cwd() / 'Cargo.toml'} at {start}")
    revision = release_revision(start)
    version = version_at(revision)
    tag = f"v{version}"
    prefix = f"{APP}-{version}"
    title = f"{APP} {version}"
    work = Path(os.environ["RUNNER_TEMP"]).resolve()
    archive = work / f"{prefix}.tar.gz"
    notes = work / f"{prefix}.md"
    copy = work / f"{prefix}.download"
    log(f"PACKAGE {revision} from {Path.cwd()} in {archive}")
    git("archive", "--format=tar.gz", f"--prefix={prefix}/", "-o", archive, revision)
    log(f"VERIFY {archive} against the tracked files and executable modes")
    subprocess.run(["python3", "-IB", "packaging/verify.py", "archive", str(archive)], check=True)
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    log(f"VERIFY {archive} SHA-256 {digest}")
    changelog = Path("CHANGELOG.md").resolve()
    log(f"READ {changelog}")
    section = changelog.read_text().split("\n## ")[1]
    description = summary(start)
    if description == f"Set KamiruCho version {version}":
        description = summary(f"{start}^")
    changes = section.split("\n", 1)[1].strip() if section.startswith(version + " ") else description
    changes += ("\n\nFor a running installation, open `./kamirucho.sh` and choose **3 → 3**. "
                "Viewing and recording pause if the app restarts.")
    log(f"WRITE release notes to {notes}")
    notes.write_text(f"{title}\n\n{changes}\n\n"
                     f"Source commit {revision}\n\nSHA-256 {digest}\n")
    if revision != start and git("rev-parse", "origin/main") == start:
        log(f"PUSH {revision} to {repo} main by fast-forward")
        git("push", "origin", "HEAD:refs/heads/main")
    # Never move a tag or replace assets on a public release.
    log(f"CHECK {repo} for release {tag}")
    existing = subprocess.run(["gh", "release", "view", tag, "--repo", repo, "--json", "tagName"],
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if existing.returncode:
        log(f"PUBLISH {archive} and {notes} to {repo} at {tag}")
        subprocess.run(["gh", "release", "create", tag, str(archive), "--repo", repo,
                        "--target", revision, "--prerelease", "--latest=false",
                        "--title", title, "--notes-file", str(notes)], check=True)
    log(f"READ {repo} release {tag} and its tag target")
    target = read("gh", "api", f"repos/{repo}/commits/{tag}", "--jq", ".sha")
    release = json.loads(read("gh", "release", "view", tag, "--repo", repo,
                              "--json", "body,isDraft,isPrerelease,assets,tagName"))
    require(target == revision and release["tagName"] == tag and release["isPrerelease"]
            and not release["isDraft"] and revision in release["body"] and digest in release["body"]
            and version in release["body"] and [v["name"] for v in release["assets"]] == [archive.name],
            "Check the published tag, release notes and file list.")
    log(f"DOWNLOAD {repo} release {tag} to {copy}")
    subprocess.run(["gh", "release", "download", tag, "--repo", repo, "--pattern", archive.name,
                    "--output", str(copy)], check=True)
    require(copy.read_bytes() == archive.read_bytes(), "The published archive differs from the Git archive.")
    log(f"VERIFY {tag} and {copy} match {revision}")


if __name__ == "__main__":
    main()
