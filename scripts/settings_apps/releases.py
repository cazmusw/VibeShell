"""Read-only release metadata and pinned artifact identity for configured sources.
Adapted from the user's NIXOS-CONFIG/tools/mosaic-updater/backend.py at 0236db5.
No source checkout is written. Network work only follows an explicit GTK action.
"""
import json
import re
from dataclasses import dataclass
from urllib.error import HTTPError
from urllib.request import Request, urlopen

REPOSITORIES = {"labwc":"labwc/labwc", "proton-ge-bin":"GloriousEggroll/proton-ge-custom",
                "xpipe":"xpipe-io/xpipe",
                **{f"{n}craft":f"storytold/{n}craft" for n in ("deck","grid","word","photo","pdf")}}
USER_AGENT = {"User-Agent":"Mosaic-Settings/1"}

@dataclass(frozen=True)
class Release:
    version: str
    url: str
    digest: str = ""
    build: str = ""


def request(url, as_json=True):
    with urlopen(Request(url, headers=USER_AGENT), timeout=12) as result:
        body = result.read(2*1024*1024 + 1)
    if len(body) > 2*1024*1024:
        raise ValueError("Upstream response exceeds 2 MiB")
    return json.loads(body) if as_json else body.decode("utf-8").strip()


def github_release(repo):
    try:
        release = request(f"https://api.github.com/repos/{repo}/releases/latest")
        return release["tag_name"], release["assets"]
    except HTTPError as error:
        if error.code != 429 and (error.code != 403 or error.headers.get("X-RateLimit-Remaining") != "0"):
            raise

    page = f"https://github.com/{repo}/releases"
    with urlopen(Request(f"{page}/latest", headers=USER_AGENT), timeout=12) as response:
        location = response.geturl()
    prefix = f"{page}/tag/"
    if not location.startswith(prefix):
        raise ValueError("GitHub не указал тег последнего релиза.")
    return location.removeprefix(prefix), None


def upstream(name):
    if name == "idea":
        result = request("https://data.services.jetbrains.com/products/releases?code=IIU&latest=true&type=release")
        release = result["IIU"][0]
        build = release["build"]
        download = release["downloads"]["linux"]
        if not re.fullmatch(r"[0-9.]+", build) or not re.fullmatch(r"[0-9]+(?:[.][0-9]+)*(?:[-+][A-Za-z0-9.]+)?", str(release.get("version",""))):
            raise ValueError("JetBrains вернул неизвестный формат номера сборки")
        version = release["version"]
        url = f"https://download.jetbrains.com/idea/idea-{version}.tar.gz"
        digest = request(url + ".sha256", as_json=False).split()[0] if download["link"] == url and download.get("checksumLink") == url + ".sha256" else ""
        return Release(version, url, digest, build)

    repo = REPOSITORIES[name]
    tag, assets = github_release(repo)
    version = tag.removeprefix("v")
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._+-]{0,62}", version):
        raise ValueError("Неподдерживаемый тег выпуска")
    if name == "labwc":
        return Release(version, f"https://github.com/{repo}/archive/refs/tags/{tag}.tar.gz")
    filename = {
        "xpipe": f"xpipe-portable-linux-x86_64.tar.gz",
        "proton-ge-bin": f"{tag}-x86_64.tar.gz",
    }.get(name, f"{name}-{version}-linux-x86_64.AppImage")
    path = f"/{repo}/releases/download/{tag}/{filename}"
    url = f"https://github.com{path}"
    if assets is None:
        page = request(f"https://github.com/{repo}/releases/expanded_assets/{tag}", as_json=False)
        if f'href="{path}"' in page:
            return Release(version, url)
        assets = []
    asset = next((asset for asset in assets if asset["name"] == filename), None)
    if not asset:
        raise ValueError("В выпуске нет архива Linux x86_64 для этой конфигурации")
    return Release(version, url, (asset.get("digest") or "").removeprefix("sha256:"))



def pin(name, release, nix):
    unpack = name in ("labwc","xpipe")
    if not unpack and re.fullmatch(r"[0-9a-f]{64}", release.digest):
        digest = release.digest
    else:
        flags = ["--unpack", "--name", "source"] if unpack else []
        digest = json.loads(nix("store", "prefetch-file", "--json", *flags, release.url))["hash"]
    if name == "labwc":
        return {"version":release.version,"hash":digest}
    if name in ("xpipe","proton-ge-bin"):
        return {"expectedVersion":release.version,"archiveHash":digest}
    fields = {"version":release.version, "sha256":digest}
    if name == "idea":
        fields["buildNumber"] = release.build
    return fields
