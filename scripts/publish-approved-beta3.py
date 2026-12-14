"""One approved Blueberry preview. No rebuilding and no changes to existing releases."""
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import re
import subprocess
import tempfile
from zipfile import ZipFile

REPO = 'Drtxdt/Blueberry'
VERSION = '1.0.0-beta.3'
TAG = 'v' + VERSION
SOURCE = '1a9629aef3f5c85d49ff8d7b8316efb5ba037fbe'
CI, OVERLAY = 49328996335, 49328996183
CORE = f'blueberry-{TAG}-windows-x64.zip'
MANIFEST = f'blueberry-{TAG}-release.json'
SUMMARY = f'blueberry-{TAG}-validation-summary.json'
INPUTS = ('blueberry-windows-x64', 'blueberry-terminal-component-windows-x64')
EVIDENCE = Path(f'docs/benchmarks/v1.0/{TAG}-prerelease.json')
NOTES = Path(f'docs/{TAG}-release-notes.md')


def sha(blob):
    return hashlib.sha256(blob).hexdigest()


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def checked_archive(raw, manifest_name):
    with ZipFile(io.BytesIO(raw)) as package:
        # The Terminal exporter keeps one empty XAML directory alongside its files.
        directories = [i for i in package.infolist() if i.is_dir()]
        require(not directories or (manifest_name == 'component.json' and len(directories) == 1
                and directories[0].filename == '_xaml/Microsoft.UI.Xaml/'
                and directories[0].file_size == 0 and package.read(directories[0]) == b''),
                'Unexpected directory in archive')
        names = [i.filename for i in package.infolist() if not i.is_dir()]
        manifest = json.loads(package.read(manifest_name).decode('utf-8-sig'))
        files = manifest['files']
        expected = {f['path'] for f in files} | {manifest_name}
        require(len(names) == len(files) + 1 == len(expected) == len(set(n.lower() for n in names))
                and set(names) == expected, 'Manifest inventory mismatch')
        require(manifest['platform'] == 'windows-x64', 'Platform mismatch')
        for entry in files:
            path = PurePosixPath(entry['path'])
            require(not path.is_absolute() and '..' not in path.parts and ':' not in str(path)
                    and chr(92) not in str(path), 'Unsafe archive path')
            content = package.read(entry['path'])
            require(len(content) == entry['bytes'] and sha(content) == entry['sha256'].lower(), entry['path'])
        return manifest


def verify_assets(assets):
    terminal, = [n for n in assets if re.fullmatch(r'blueberry-terminal-component-v[\w.-]+-windows-x64\.zip', n)]
    require(set(assets) == {CORE, MANIFEST, terminal, CORE+'.sha256', terminal+'.sha256', 'install.ps1'},
            'Unexpected asset set')
    for name in (CORE, terminal):
        require(assets[name+'.sha256'].decode('utf-8-sig').lower().split() == [sha(assets[name]), name.lower()], name)
    core = checked_archive(assets[CORE], 'release.json')
    require(core['version'] == VERSION and core['package_kind'] == 'core' and not core['signed'], 'Core identity')
    build = core['build']
    require(build['commit'] == SOURCE and build['dirty'] is False and build['profile'] == 'release'
            and build['allocation_diagnostics'] is False, 'Build identity')
    with ZipFile(io.BytesIO(assets[CORE])) as pkg:
        require(assets[MANIFEST] == pkg.read('release.json'), 'External manifest mismatch')
        require(assets['install.ps1'] == pkg.read('install.ps1'), 'Installer mismatch')
        require(assets['install.ps1'].replace(b'\r\n', b'\n') ==
                Path('install.ps1').read_bytes().replace(b'\r\n', b'\n'), 'Installer differs from source')
        require(len(core['files']) == 28 and pkg.read('blueberry.exe').startswith(b'MZ'), 'Incomplete core')
        fig = Path('specs/fig/LICENSE').read_text(encoding='utf8').strip()
        require(fig in pkg.read('THIRD-PARTY-NOTICES.txt').decode('utf-8-sig').replace('\r\n','\n'), 'Fig notice')
    comp = checked_archive(assets[terminal], 'component.json')
    require(len(comp['files']) == 84 and comp['package_kind']=='terminal' and comp['product']=='Blueberry.Terminal'
            and terminal == f"blueberry-terminal-component-v{comp['version']}-windows-x64.zip", 'Component identity')
    return core, comp


def unpack(downloads):
    assets = {}
    for name in INPUTS:
        with ZipFile(io.BytesIO(downloads[name])) as archive:
            for item in archive.infolist():
                if item.is_dir():
                    continue
                fname = PurePosixPath(item.filename).name
                require(fname not in assets, 'Ambiguous asset')
                assets[fname] = archive.read(item)
    verify_assets(assets)
    return assets


def request(path, payload=None, method=None, binary=False):
    args = ['gh', 'api', f'repos/{REPO}/{path}', '--method', method or ('POST' if payload is not None else 'GET')]
    # The Actions endpoint redirects from the JSON API to a signed archive.
    # Release attachments require an explicit binary representation.
    if binary and path.startswith('releases/assets/'):
        args += ['-H', 'Accept: application/octet-stream']
    if payload is not None:
        args += ['--input', '-']
    body = json.dumps(payload).encode() if payload is not None else None
    data = subprocess.run(args, input=body, stdout=subprocess.PIPE, check=True, timeout=180).stdout
    return data if binary else json.loads(data)


def confirm_ci():
    for run_id, path in ((CI, 'ci.yml'), (OVERLAY, 'wt-overlay-prototype.yml')):
        run = request(f'actions/runs/{run_id}')
        require(run['head_sha']==SOURCE and run['head_branch']=='main' and run['event']=='push'
                and run['status']=='completed' and run['conclusion']=='success'
                and run['path']=='.github/workflows/'+path, 'CI identity or result mismatch')
    jobs = request(f'actions/runs/{CI}/jobs?per_page=100')['jobs']
    passed = {j['name'] for j in jobs if j['conclusion']=='success'}
    require({'package','quick','format','Core / windows-2022','Core / ubuntu-24.04','Core / macos-15',
             'Windows PowerShell 5.1 / PSReadLine 2.0.0', 'Windows PowerShell 5.1 / PSReadLine 2.4.5',
             'PowerShell 7 / PSReadLine 2.4.5 / pipe','PowerShell 7 / PSReadLine 2.4.5 / osc'} <= passed
            and sum(n.startswith('Terminal regression x60 / ') for n in passed)==4, 'Missing required jobs')
    require(request('branches/main')['commit']['sha']==SOURCE, 'Main moved since approval')


def get_tag():
    match = [r for r in request('git/matching-refs/tags/'+TAG) if r['ref']=='refs/tags/'+TAG]
    if not match:
        return None
    obj = match[0]['object']
    require(obj['type']=='tag', 'An unrelated tag already exists')
    tag = request('git/tags/'+obj['sha'])
    require(tag['tag']==TAG and tag['object']['type']=='commit' and tag['object']['sha']==SOURCE, 'Wrong tag')
    return obj['sha']


def promote():
    require(os.environ.get('GITHUB_REPOSITORY') == REPO and os.environ.get('GITHUB_ACTOR') == REPO.split('/')[0]
            and os.environ.get('GITHUB_REF')=='refs/heads/codex/blueberry-beta3-release', 'Unapproved publisher')
    report = json.loads(EVIDENCE.read_bytes())
    require(report['source_commit']==SOURCE and report['version']==VERSION and report['ci']['run_id']==CI
            and report['ci']['native_run_id']==OVERLAY and report['stable_qualification_passed'] is False
            and report['scope']=='single_prerelease' and report['known_issues'], 'Wrong approval scope')
    confirm_ci()
    require(request('releases/latest')['tag_name']=='v0.5.3', 'Stable release changed')
    existing = [x for x in request('releases?per_page=100') if x['tag_name']==TAG]
    require(not existing or (len(existing)==1 and existing[0]['draft'] and existing[0]['prerelease']
            and existing[0]['target_commitish']==SOURCE), 'Never overwrite a published or unrelated release')
    tag_sha = get_tag()
    downloads = {}
    for name in INPUTS:
        record = report['artifacts'][name]
        item = request(f"actions/artifacts/{record['id']}")
        require(item['name']==name and item['workflow_run']['id']==CI and not item['expired']
                and item['digest']==record['digest'], 'Unexpected CI artifact')
        data = request(f"actions/artifacts/{record['id']}/zip", binary=True)
        require('sha256:'+sha(data)==record['digest'], 'Artifact checksum')
        downloads[name] = data
    assets = unpack(downloads)
    require({k:sha(v) for k,v in assets.items()}==report['asset_sha256'], 'Local verification mismatch')
    assets[SUMMARY]=EVIDENCE.read_bytes()
    notes=NOTES.read_text(encoding='utf8')
    require(sha(NOTES.read_bytes()) == report['notes_sha256'], 'Wrong release notes')
    fields={'name':'Blueberry 1.0 Beta 3 · Windows x64','tag_name':TAG,'target_commitish':SOURCE,
            'body':notes,'prerelease':True,'make_latest':'false'}
    release = existing[0] if existing else request('releases', dict(fields, draft=True))
    rid = release['id']
    require(release['draft'] and release['prerelease'], 'Expected a preview draft')
    def inventory():
        rows = request(f'releases/{rid}/assets?per_page=100')
        for a in rows:
            n=a['name']
            require(n in assets and a['size']==len(assets[n]) and a['state']=='uploaded'
                    and a['digest']=='sha256:'+sha(assets[n]), 'Unexpected draft attachment')
        return {a['name']:a for a in rows}
    prior=inventory()
    with tempfile.TemporaryDirectory() as tmp:
        for name,raw in assets.items():
            if name in prior:
                continue
            path=Path(tmp)/name
            path.write_bytes(raw)
            subprocess.run(['gh','release','upload',TAG,str(path),'--repo',REPO],check=True,timeout=240)
    checked=inventory()
    require(set(checked)==set(assets), 'Missing draft attachment')
    for name,a in checked.items():
        require(request(f"releases/assets/{a['id']}",binary=True)==assets[name], 'Uploaded bytes differ')
    confirm_ci()
    if tag_sha is None:
        annotated = request('git/tags', {'tag':TAG,'message':f'Blueberry {TAG} Windows x64 preview',
                                        'object':SOURCE,'type':'commit'})
        request('git/refs',{'ref':'refs/tags/'+TAG,'sha':annotated['sha']})
    require(get_tag(), 'No tag')
    require(request(f'releases/{rid}')['draft'], 'Draft unexpectedly published')
    public = request(f'releases/{rid}',dict(fields,draft=False),method='PATCH')
    require(public['prerelease'] and not public['draft'] and public['published_at'], 'Publication status')
    require(request('releases/latest')['tag_name']=='v0.5.3', 'Stable channel changed')
    print('Verified and published',public['html_url'])


if __name__=='__main__':
    promote()
