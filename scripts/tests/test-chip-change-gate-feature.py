"""Exercise the feature gate through the public CLI and a real isolated ledger."""
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
FIXTURE = runpy.run_path(str(HERE / 'test-chip-change-gate-split.py'))
GATE = HERE.parent / 'chip-change-gate.py'
PROJECT = 'project-' + '1' * 64
REGISTRY = 'src/registry.rs'
IDS = tuple(f'FEAT-proj-cb4a27fd-{n:04d}' for n in range(1, 5))
COMMANDS = tuple(f'python3 test.py {n}' for n in range(1, 5))


class FeatureGate(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        sandbox = Path(tmp.name).resolve()
        self.root = sandbox / 'repo'
        self.root.mkdir()
        self.env = dict(os.environ, HOME=str(sandbox), APPSDK_HOME=str(sandbox / '.appsdk'))
        self.receipt = self.root / 'receipt.json'
        self.log = sandbox / 'runs'
        FIXTURE['init_git_repo'](self.root)
        FIXTURE['write_base_registry'](self.root)
        (self.root / '.appsdk').mkdir()
        (self.root / '.appsdk/project.json').write_text(json.dumps(dict(
            project_id=PROJECT, skeleton='src/skeleton', operators='src/operators',
            config='src/config', blackbox_test_command='python3 test.py')))
        (self.root / 'test.py').write_text('''from pathlib import Path
import sys
import os
sandbox = Path(os.environ['HOME'])
case = sys.argv[1]
with open(sandbox / 'runs', 'a') as log:
    print(case, file=log)
assert 'FeaturePolicy' in Path('src/registry.rs').read_text()
sys.exit(int((sandbox / ('fail-' + case)).exists()))
''')
        for version in range(2):
            lines = ['appsdk-feature: ' + json.dumps(dict(
                feature_id=IDS[i], acceptance_cmd=COMMANDS[i], files=[REGISTRY]))
                for i in (2 * version, 2 * version + 1)]
            text = '\n'.join(['Registry feature', *lines])
            (self.root / 'request.json').write_text(json.dumps(dict(
                project_id=PROJECT, operation='create', base_version=0,
                requirement_id=f'req-{version}', request_id=f'request-{version}', text=text,
                authorization=dict(role='user', source='fixture', original_text=text))))
            self.call('appsdk', 'requirements', 'apply', '.', '--input', 'request.json')
        self.call('appsdk', 'requirements', 'verify', '.')
        self.call('git', 'add', '.')
        self.call('git', 'commit', '-qm', 'initial registry')
        path = self.root / REGISTRY
        path.write_text(path.read_text().replace('AuthPolicy', 'FeaturePolicy'))
        self.call('git', 'add', REGISTRY)
        self.check(ok=False)

    def call(self, *args, ok=True):
        result = subprocess.run(args, cwd=self.root, env=self.env, capture_output=True, text=True)
        output = result.stdout + result.stderr
        self.assertNotIn('Traceback (most recent call last)', output)
        self.assertNotIn('usage: chip-change-gate', output)
        self.assertEqual(result.returncode == 0, ok, (args, output))
        return output

    def gate(self, action, *args, ok=True):
        return self.call(sys.executable, GATE, action, '--root', self.root,
                         '--receipt', self.receipt, *args, ok=ok)

    def record(self, i, rid=None, feature=None, files=(REGISTRY,), ok=True):
        self.gate('record-feature', '--feature-id', feature or IDS[i],
                  '--requirement-id', rid or f'req-{i // 2}', '--files', *files, ok=ok)

    def verify(self, i, command=None, ok=True):
        self.gate('verify-feature', '--feature-id', IDS[i],
                  '--acceptance-cmd', command or COMMANDS[i], ok=ok)

    def check(self, ok=True, ids=IDS):
        return self.gate('check', '--staged', '--commit-msg', 'feat: ' + ' '.join(ids), ok=ok)

    def register(self):
        for i in range(len(IDS)):
            self.record(i)

    def complete(self):
        self.register()
        for i in range(len(IDS)):
            self.verify(i)
        self.assertIn('feature', self.check().lower())

    def test_all_items_same_chip_no_implicit_execution(self):
        for i in range(3):
            self.record(i)
        self.check(ok=False)
        self.record(3)
        self.assertFalse(self.log.exists())
        for i in range(4):
            self.check(ok=False)
            self.verify(i)
        self.check(ok=False, ids=IDS[:-1])
        self.check()
        self.gate('check', '--staged')
        self.assertEqual(self.log.read_text().splitlines(), ['1', '2', '3', '4'])

    def test_untracked_acceptance_module(self):
        self.assert_untracked_python_module_rejected()

    def test_inherited_pythonpath(self):
        self.env['PYTHONPATH'] = str(self.root)
        self.assert_untracked_python_module_rejected()

    def test_inherited_node_path(self):
        self.env['NODE_PATH'] = str(self.root)
        script = self.root / 'test.py'
        script.write_text('import subprocess\n'
                          'subprocess.run(["node", "-e", "try { require(\'fixture_only_module\'); } '
                          'catch (error) { console.error(error.message); process.exitCode = 1; }"], check=True)\n'
                          + script.read_text())
        self.call('git', 'add', 'test.py')
        (self.root / 'fixture_only_module.js').write_text('module.exports = true;\n')
        stderr = self.assert_untracked_module_rejected()
        self.assertIn("Cannot find module 'fixture_only_module'", stderr)

    def assert_untracked_python_module_rejected(self):
        script = self.root / 'test.py'
        script.write_text('import fixture_only_module\n' + script.read_text())
        self.call('git', 'add', 'test.py')
        (self.root / 'fixture_only_module.py').write_text('ready = True\n')
        stderr = self.assert_untracked_module_rejected()
        self.assertEqual(stderr.splitlines()[-1],
                         "ModuleNotFoundError: No module named 'fixture_only_module'")

    def assert_untracked_module_rejected(self):
        self.register()
        # Only the projected acceptance process should fail to import the module.
        proc = subprocess.run(
            [sys.executable, GATE, 'verify-feature', '--root', self.root,
             '--receipt', self.receipt, '--feature-id', IDS[0], '--acceptance-cmd', COMMANDS[0]],
            cwd=self.root, env=self.env, capture_output=True, text=True)
        self.assertEqual(proc.returncode, 2, proc.stderr)
        self.assertEqual(proc.stdout, '')
        error = json.loads(proc.stderr)
        self.assertIs(error['ok'], False)
        self.assertEqual(error['error'], 'FEATURE_ACCEPTANCE_FAILED')
        self.assertEqual(error['feature_id'], IDS[0])
        result = error['result']
        self.assertEqual(result['exit_code'], 1)
        self.assertEqual(json.loads(self.receipt.read_text())['results'], {})
        self.assertFalse(self.log.exists())
        self.check(ok=False)
        return result['stderr_tail']

    def test_non_chip_after_feature_with_retained_receipt(self):
        self.complete()
        self.call('git', 'commit', '-qm', 'feat: ' + ' '.join(IDS))
        (self.root / 'notes.md').write_text('Documentation only\n')
        self.call('git', 'add', 'notes.md')
        result = json.loads(self.gate('check', '--staged', '--commit-msg', 'docs: notes'))
        self.assertEqual(result['gate'], 'pass_non_chip')
        self.assertEqual(result['changed_files'], ['notes.md'])

    def test_files_cannot_hide_staged_chip(self):
        self.register()
        self.gate('check', '--files', 'test.py', ok=False)

    def test_false_binding_or_command(self):
        self.record(0, rid='req-1', ok=False)
        self.record(0, feature='FEAT-proj-cb4a27fd-0099', ok=False)
        self.record(0, files=(REGISTRY, 'test.py'), ok=False)
        self.register()
        self.verify(0, command=COMMANDS[1], ok=False)
        self.assertFalse(self.log.exists())
        self.check(ok=False)

    def test_failed_reverification_invalidates_green(self):
        self.complete()
        (self.log.parent / 'fail-2').touch()
        self.verify(1, ok=False)
        self.check(ok=False)
        self.assertEqual(self.log.read_text().splitlines(), ['1', '2', '3', '4', '2'])

    def test_staged_change_invalidates_green(self):
        self.complete()
        path = self.root / REGISTRY
        path.write_text(path.read_text().replace('FeaturePolicy', 'OtherPolicy'))
        self.call('git', 'add', REGISTRY)
        self.check(ok=False)

    def test_forged_receipt_binding(self):
        self.complete()
        original = self.receipt.read_text()
        self.assertIn(IDS[0], original)
        self.receipt.write_text(original.replace(IDS[0], 'FEAT-proj-cb4a27fd-0099'))
        self.check(ok=False)


if __name__ == '__main__':
    unittest.main()
