#!/usr/bin/env python3
"""Prepare the generated Tauri Android project for its native image capture picker.

Run after `tauri android init`. No new dependencies or broad storage permissions.
Existing manifest elements and FileProvider settings are retained.
"""
from pathlib import Path
import argparse
from xml.dom import minidom

ANDROID = 'http://schemas.android.com/apk/res/android'
ACTION = 'android.media.action.IMAGE_CAPTURE'


def children(node, name):
    return [child for child in node.childNodes if child.nodeType == child.ELEMENT_NODE and child.tagName == name]


def attr(node, name):
    return node.getAttributeNS(ANDROID, name)


def add(parent, tag, **attrs):
    doc = parent.ownerDocument
    node = doc.createElement(tag)
    for key, value in attrs.items():
        if key.startswith('android_'):
            node.setAttributeNS(ANDROID, 'android:' + key[8:], value)
        else:
            node.setAttribute(key, value)
    parent.appendChild(doc.createTextNode('\n    '))
    parent.appendChild(node)
    parent.appendChild(doc.createTextNode('\n'))
    return node


def write_if_changed(path, doc, changed):
    if changed:
        path.parent.mkdir(parents=True, exist_ok=True)
        temp = path.with_suffix(path.suffix + '.camera-tmp')
        temp.write_bytes(doc.toxml(encoding='UTF-8'))
        temp.replace(path)
        print(f'Updated {path}')
    else:
        print(f'Already configured: {path}')


def configure(main: Path):
    manifest_path = main / 'AndroidManifest.xml'
    if not manifest_path.is_file():
        raise SystemExit('Android project not generated. Run npm --workspace App run tauri -- android init first.')
    manifest = minidom.parse(str(manifest_path))
    root = manifest.documentElement
    apps = children(root, 'application')
    if len(apps) != 1:
        raise SystemExit('Expected one Android application element; no files changed.')
    app = apps[0]
    changed = False
    queries = children(root, 'queries')
    if not any(attr(a, 'name') == ACTION for q in queries for i in children(q, 'intent') for a in children(i, 'action')):
        query = queries[0] if queries else add(root, 'queries')
        add(add(query, 'intent'), 'action', android_name=ACTION)
        changed = True
    providers = [p for p in children(app, 'provider') if attr(p, 'authorities') in ('${applicationId}.fileprovider', 'com.mkp.gatestartpunkt.fileprovider')]
    if len(providers) > 1:
        raise SystemExit('Multiple matching FileProviders; inspect the Android manifest before continuing.')
    if providers:
        provider = providers[0]
        if attr(provider, 'exported') != 'false' or attr(provider, 'grantUriPermissions') != 'true':
            raise SystemExit('Existing FileProvider must be non-exported with URI grants enabled; inspect the manifest.')
    else:
        provider = add(app, 'provider', android_name='androidx.core.content.FileProvider', android_authorities='${applicationId}.fileprovider', android_exported='false', android_grantUriPermissions='true')
        changed = True
    meta = [m for m in children(provider, 'meta-data') if attr(m, 'name') == 'android.support.FILE_PROVIDER_PATHS']
    if len(meta) > 1:
        raise SystemExit('Multiple FileProvider path declarations; inspect the manifest.')
    if meta:
        resource = attr(meta[0], 'resource')
    else:
        resource = '@xml/gate_camera_paths'
        add(provider, 'meta-data', android_name='android.support.FILE_PROVIDER_PATHS', android_resource=resource)
        changed = True
    if not resource.startswith('@xml/') or not resource[5:].replace('_', '').isalnum():
        raise SystemExit('Unexpected FileProvider path resource; inspect the manifest.')
    paths_file = main / 'res' / 'xml' / (resource[5:] + '.xml')
    if paths_file.exists():
        paths_doc = minidom.parse(str(paths_file))
    else:
        paths_doc = minidom.parseString('<paths/>')
    paths_root = paths_doc.documentElement
    if paths_root.tagName != 'paths':
        raise SystemExit('Unexpected FileProvider paths XML; inspect the resource.')
    external = children(paths_root, 'external-files-path')
    # Wry writes captured images in the app-specific external Pictures directory.
    paths_changed = not any(p.getAttribute('path').rstrip('/') in ('', '.', 'Pictures') for p in external)
    if paths_changed:
        name = 'gate_camera_pictures'
        names = {p.getAttribute('name') for p in paths_root.childNodes if p.nodeType == p.ELEMENT_NODE}
        while name in names:
            name += '_new'
        add(paths_root, 'external-files-path', name=name, path='Pictures/')
    write_if_changed(paths_file, paths_doc, paths_changed or not paths_file.exists())
    write_if_changed(manifest_path, manifest, changed)
    if any(attr(p, 'name') == 'android.permission.CAMERA' for p in children(root, 'uses-permission')):
        print('Existing CAMERA permission retained; Android may ask the user to grant it.')
    print('Camera chooser configuration ready. Rebuild and test on a physical Android tablet.')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--main-dir', type=Path, default=Path(__file__).resolve().parents[1] / 'gen/android/app/src/main')
    configure(parser.parse_args().main_dir)
