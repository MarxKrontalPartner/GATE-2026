import importlib.util
import tempfile
import unittest
from pathlib import Path
import xml.etree.ElementTree as ET

script = Path(__file__).resolve().parents[2] / 'src-tauri/scripts/configure_android_camera.py'
spec = importlib.util.spec_from_file_location('configure_android_camera', script)
config = importlib.util.module_from_spec(spec)
spec.loader.exec_module(config)
A = '{http://schemas.android.com/apk/res/android}'

class AndroidCameraConfigTests(unittest.TestCase):
    def test_existing_provider_preserved_and_idempotent(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            manifest = root / 'AndroidManifest.xml'
            manifest.write_text('''<manifest xmlns:android="http://schemas.android.com/apk/res/android"><uses-permission android:name="android.permission.INTERNET"/><application><provider android:name="androidx.core.content.FileProvider" android:authorities="${applicationId}.fileprovider" android:exported="false" android:grantUriPermissions="true"><meta-data android:name="android.support.FILE_PROVIDER_PATHS" android:resource="@xml/file_paths"/></provider><activity android:name=".MainActivity"/></application></manifest>''')
            paths = root / 'res/xml/file_paths.xml'
            paths.parent.mkdir(parents=True)
            paths.write_text('<paths><cache-path name="existing" path="."/></paths>')
            config.configure(root)
            original = (manifest.read_bytes(), paths.read_bytes())
            config.configure(root)
            self.assertEqual(original, (manifest.read_bytes(), paths.read_bytes()))
            doc = ET.parse(manifest)
            self.assertEqual(doc.find('queries/intent/action').get(A+'name'), config.ACTION)
            self.assertIsNotNone(doc.find('application/activity'))
            self.assertEqual(len(doc.findall('uses-permission')), 1)
            self.assertEqual(ET.parse(paths).find('external-files-path').get('path'), 'Pictures/')
            self.assertIsNotNone(ET.parse(paths).find('cache-path'))
    def test_missing_provider_gets_private_picture_path(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            manifest = root / 'AndroidManifest.xml'
            manifest.write_text('<manifest xmlns:android="http://schemas.android.com/apk/res/android"><application/></manifest>')
            config.configure(root)
            provider = ET.parse(manifest).find('application/provider')
            self.assertEqual(provider.get(A+'exported'), 'false')
            self.assertEqual(provider.get(A+'grantUriPermissions'), 'true')
            self.assertEqual(ET.parse(root / 'res/xml/gate_camera_paths.xml').find('external-files-path').get('path'), 'Pictures/')
    def test_insecure_existing_provider_refused(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            manifest = root / 'AndroidManifest.xml'
            original = '<manifest xmlns:android="http://schemas.android.com/apk/res/android"><application><provider android:authorities="${applicationId}.fileprovider" android:exported="true"/></application></manifest>'
            manifest.write_text(original)
            with self.assertRaises(SystemExit): config.configure(root)
            self.assertEqual(manifest.read_text(), original)

if __name__ == '__main__': unittest.main()
