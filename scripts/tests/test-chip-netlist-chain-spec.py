"""Black-box chip-netlist tests for Rust const specs and their live bindings."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


ARITIES = (2, 3, 4)
STEPS = ('Guard', 'Plan', 'Apply', 'Finish')
FUNCTIONS = ('check_scope', 'make_plan', 'apply_plan', 'finish_plan')
PORTS = ('request', 'scoped', 'planned', 'applied', 'receipt')


def chain(n):
    steps = '\n'.join(
        f'        ChipStepSpec::new("{STEPS[i]}", "{PORTS[i]}", "{PORTS[i+1]}", Effect::Pure),'
        for i in range(n)
    )
    functions = ',\n        '.join(FUNCTIONS[:n])
    return f'''pub const SPEC_{n}: ChipChainSpec<{n}> = ChipChainSpec::new(
    "Route{n}", "request", "{PORTS[n]}",
    [
{steps}
    ],
);

pub fn route_{n}<'a>(
) -> impl CompositeChip<RoutePolicy, Request<'a>, Output> {{
    Chain{n}::new(
        &SPEC_{n},
        {functions},
    )
}}
'''


ROWS = [('Guard', 'L0', 'scoped')] + [(f'Route{n}', 'L2', PORTS[n]) for n in ARITIES]
SOURCE = '// @chip:circuit-pure\n' + ''.join(map(chain, ARITIES))


class ChainSpecTests(unittest.TestCase):
    def scan(self, source, rows=ROWS, expected=2):
        registry = ''.join(f'''    ChipRegistryRow {{
        chip_id: "{name}", tier: "{tier}", cold_policy: "RoutePolicy",
        in_port: "request", out_port: "{port}", effect: "Pure",
        owner: "routes", sealed_ref: "",
    }},
''' for name, tier, port in rows)
        with tempfile.TemporaryDirectory() as root:
            src = Path(root) / 'src'
            src.mkdir()
            (src / 'registry.rs').write_text('''// @''' + '''table:objects module=routes
pub const OBJECTS: &[ObjectRule] = &[
    ObjectRule::new("Route", "id", "routes.json", "list", "route", true),
];

// @''' + '''table:chips module=chip_registry
pub const CHIP_REGISTRY: &[ChipRegistryRow] = &[
''' + registry + '];\n')
            (src / 'routes.rs').write_text(source)
            result = subprocess.run([sys.executable, SCANNER, 'build', '--root', root, '--strict',
                                     '--require-registry', '--enforce-reuse', '--enforce-zero-branch'],
                                    capture_output=True, text=True)
        self.assertTrue(result.stdout, result.stderr)
        data = json.loads(result.stdout)
        self.assertEqual(result.returncode, expected, [data['registry_errors'], data['topology_errors'],
                                                       data['reuse_errors'], data['zero_branch_errors']])
        return data

    def test_bound_steps_and_wires(self):
        data = self.scan(SOURCE, expected=0)
        routes = [f'Route{n}' for n in ARITIES]
        self.assertEqual(data['reuse_metrics']['l0_reuse_fanin'], {'Guard': routes})
        self.assertCountEqual([c['id'] for c in data['circuits']], routes)
        for c in data['circuits']:
            n = int(c['id'][-1])
            self.assertEqual((c['fn'], c['cold_input']), (f'route_{n}', 'RoutePolicy'))
            self.assertEqual((c['entry_port'], c['exit_port']), ('request', PORTS[n]))
            self.assertEqual(c['topo_order'], list(STEPS[:n]))
            self.assertEqual([(s['id'], s['step_fn'], s['effect']) for s in c['chips']],
                             [(STEPS[i], FUNCTIONS[i], 'Pure') for i in range(n)])
            nodes = ('request', *STEPS[:n], PORTS[n])
            self.assertEqual([(w['from'], w['to'], w['port']) for w in c['wires']],
                             list(zip(nodes, nodes[1:], PORTS)))

    def test_registry_both_directions(self):
        for rows, kind, name in [(ROWS[:-1], 'UNREGISTERED_CHIP', 'Route4'),
                                 (ROWS + [('Absent', 'L2', 'receipt')], 'DEAD_REGISTERED_CHIP', 'Absent')]:
            with self.subTest(kind=kind):
                data = self.scan(SOURCE, rows)
                self.assertEqual([(e['kind'], e['chip_id']) for e in data['registry_errors']], [(kind, name)])

    def test_malformed_or_unbound(self):
        for old, new in [('ChipChainSpec<4>', 'ChipChainSpec<3>'),
                         ('Chain4::new', 'Chain3::new'),
                         ('&SPEC_4', '&MISSING'),
                         ('        finish_plan,', ''),
                         ('"receipt", Effect::Pure', '"receipt"'),
                         (chain(4).split('\n\n')[1], '')]:
            with self.subTest(old=old):
                data = self.scan(SOURCE.replace(old, new))
                self.assertTrue(data['topology_errors'])
                self.assertIn('Route4', [e['chip_id'] for e in data['registry_errors']
                                         if e['kind'] == 'DEAD_REGISTERED_CHIP'])

    def test_topology(self):
        for port, replacement, kind in [('applied', 'unknown', 'BROKEN_INPUT_WIRE'),
                                        ('receipt', 'other', 'MISSING_EXIT_WIRE')]:
            with self.subTest(kind=kind):
                step = '"Finish", "applied", "receipt"'
                data = self.scan(SOURCE.replace(step, step.replace(port, replacement)))
                self.assertIn(kind, [e['kind'] for e in data['topology_errors']])

    def test_decoys_cannot_satisfy_registry(self):
        fake = chain(4)
        for decoy in ['/*\n' + fake + '*/', 'const TEXT: &str = r#"' + fake + '"#;',
                      '\n'.join('// ' + line for line in fake.splitlines())]:
            with self.subTest(prefix=decoy[:10]):
                data = self.scan(SOURCE.replace(fake, decoy), ROWS + [('Finish', 'L1', 'receipt')])
                self.assertEqual(data['topology_errors'], [])
                self.assertCountEqual([(e['kind'], e['chip_id']) for e in data['registry_errors']],
                                      [('DEAD_REGISTERED_CHIP', name) for name in ('Route4', 'Finish')])


if __name__ == '__main__':
    SCANNER = sys.argv.pop(1)
    unittest.main()
