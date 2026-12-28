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
        self.call('git', 'update-ref', 'refs/remotes/origin/main', 'HEAD')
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


class StagedCoverageGate(unittest.TestCase):
    FID1 = 'FEAT-proj-cb4a27fd-0101'
    FID2 = 'FEAT-proj-cb4a27fd-0102'
    SECOND = 'src/second.rs'
    OTHER = 'src/other.rs'

    def build_repo(self, requirements, extra_files=None):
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
import os
import sys
with open(Path(os.environ['HOME']) / 'runs', 'a') as log:
    print(sys.argv[1], file=log)
assert 'FeaturePolicy' in Path('src/registry.rs').read_text()
sys.exit(int((Path(os.environ['HOME']) / ('fail-' + sys.argv[1])).exists()))
''')
        for index, features in enumerate(requirements):
            lines = ['appsdk-feature: ' + json.dumps(dict(
                feature_id=feature_id, acceptance_cmd=command, files=files))
                for feature_id, files, command in features]
            text = '\n'.join(['Registry feature', *lines])
            (self.root / 'request.json').write_text(json.dumps(dict(
                project_id=PROJECT, operation='create', base_version=0,
                requirement_id=f'req-{index}', request_id=f'request-{index}', text=text,
                authorization=dict(role='user', source='fixture', original_text=text))))
            self.call('appsdk', 'requirements', 'apply', '.', '--input', 'request.json')
        self.call('appsdk', 'requirements', 'verify', '.')
        for rel, content in (extra_files or {}).items():
            path = self.root / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content)
        self.call('git', 'add', '.')
        self.call('git', 'commit', '-qm', 'initial registry')
        self.call('git', 'update-ref', 'refs/remotes/origin/main', 'HEAD')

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

    def error(self, output):
        payload = json.loads(output)
        self.assertIs(payload['ok'], False)
        return payload

    def stage_registry(self):
        path = self.root / REGISTRY
        path.write_text(path.read_text().replace('AuthPolicy', 'FeaturePolicy'))
        self.call('git', 'add', REGISTRY)

    def test_committed_overlap_rejected_without_base(self):
        self.build_repo([[(self.FID1, [REGISTRY], 'python3 test.py 1')]])
        self.stage_registry()
        self.call('git', 'update-ref', '-d', 'refs/remotes/origin/main')
        payload = self.error(self.gate('record-feature', '--feature-id', self.FID1,
                                      '--requirement-id', 'req-0', '--files', REGISTRY, ok=False))
        self.assertEqual(payload['error'], 'BASE_REF_MISSING')
        self.assertEqual(payload['ref'], 'refs/remotes/origin/main')

    def test_committed_and_staged_files_covered_across_commits(self):
        self.build_repo([[(self.FID1, [REGISTRY, self.SECOND], 'python3 test.py 1'),
                          (self.FID2, [self.SECOND], 'python3 test.py 2')]],
                        {self.SECOND: '// @chip:circuit-pure\npub const SECOND: i32 = 1;\n'})
        second = self.root / self.SECOND
        second.write_text(second.read_text() + 'pub const SECOND_V2: i32 = 2;\n')
        self.call('git', 'add', self.SECOND)
        self.call('git', 'commit', '-qm', 'feat: committed second part')
        self.stage_registry()
        self.gate('record-feature', '--feature-id', self.FID1, '--requirement-id', 'req-0',
                  '--files', REGISTRY, self.SECOND)
        self.gate('record-feature', '--feature-id', self.FID2, '--requirement-id', 'req-0',
                  '--files', self.SECOND)
        self.gate('verify-feature', '--feature-id', self.FID1, '--acceptance-cmd', 'python3 test.py 1')
        self.gate('verify-feature', '--feature-id', self.FID2, '--acceptance-cmd', 'python3 test.py 2')
        result = json.loads(self.gate('check', '--staged', '--commit-msg', f'feat: {self.FID1} {self.FID2}'))
        self.assertEqual(result['gate'], 'pass_feature_verified')
        self.assertEqual(result['feature_ids'], [self.FID1, self.FID2])
        self.assertEqual(self.log.read_text().splitlines(), ['1', '2'])

    def test_unrelated_committed_chip_file_rejected(self):
        self.build_repo([[(self.FID1, [REGISTRY], 'python3 test.py 1')]])
        other = self.root / self.OTHER
        other.write_text('// @chip:circuit-pure\npub const OTHER: i32 = 1;\n')
        self.call('git', 'add', self.OTHER)
        self.call('git', 'commit', '-qm', 'chore: unrelated chip')
        self.stage_registry()
        payload = self.error(self.gate('record-feature', '--feature-id', self.FID1,
                                      '--requirement-id', 'req-0', '--files', REGISTRY, ok=False))
        self.assertEqual(payload['error'], 'UNCOVERED_CHIP_FILES')
        self.assertEqual(payload['files'], [self.OTHER])
        self.assertEqual(payload['feature_ids'], [self.FID1])

    def test_unrelated_staged_chip_file_rejected_by_verify_and_check(self):
        self.build_repo([[(self.FID1, [REGISTRY], 'python3 test.py 1')]])
        self.stage_registry()
        self.gate('record-feature', '--feature-id', self.FID1, '--requirement-id', 'req-0',
                  '--files', REGISTRY)
        other = self.root / self.OTHER
        other.write_text('// @chip:circuit-pure\npub const OTHER: i32 = 1;\n')
        self.call('git', 'add', self.OTHER)
        for args in (('verify-feature', '--feature-id', self.FID1, '--acceptance-cmd', 'python3 test.py 1'),
                     ('check', '--staged', '--commit-msg', f'feat: {self.FID1}')):
            payload = self.error(self.gate(*args, ok=False))
            self.assertEqual(payload['error'], 'UNCOVERED_CHIP_FILES')
            self.assertEqual(payload['files'], [self.OTHER])
        self.assertFalse(self.log.exists())

    def test_untouched_feature_not_required(self):
        self.build_repo([[(self.FID1, [REGISTRY], 'python3 test.py 1')],
                          [(self.FID2, [self.SECOND], 'python3 test.py 2')]],
                        {self.SECOND: '// @chip:circuit-pure\npub const SECOND: i32 = 1;\n'})
        self.stage_registry()
        self.gate('record-feature', '--feature-id', self.FID1, '--requirement-id', 'req-0',
                  '--files', REGISTRY)
        self.gate('verify-feature', '--feature-id', self.FID1, '--acceptance-cmd', 'python3 test.py 1')
        result = json.loads(self.gate('check', '--staged', '--commit-msg', f'feat: {self.FID1}'))
        self.assertEqual(result['feature_ids'], [self.FID1])
        self.assertEqual(self.log.read_text().splitlines(), ['1'])

    def test_staged_chip_without_active_feature_rejected(self):
        self.build_repo([[(self.FID1, [REGISTRY], 'python3 test.py 1')]])
        other = self.root / self.OTHER
        other.write_text('// @chip:circuit-pure\npub const OTHER: i32 = 1;\n')
        self.call('git', 'add', self.OTHER)
        payload = self.error(self.gate('record-feature', '--feature-id', self.FID1,
                                      '--requirement-id', 'req-0', '--files', self.OTHER, ok=False))
        self.assertEqual(payload['error'], 'UNCOVERED_CHIP_FILES')
        self.assertEqual(payload['files'], [self.OTHER])
        self.assertEqual(payload['feature_ids'], [])
        payload = self.error(self.gate('check', '--files', 'test.py', '--commit-msg', 'feat: none', ok=False))
        self.assertEqual(payload['error'], 'OMITTED_STAGED_CHIP')
        self.assertEqual(payload['files'], [self.OTHER])


if __name__ == '__main__':
    unittest.main()
