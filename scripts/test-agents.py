"""Exercise branch checks in an isolated repository with only main and a topic branch."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


class AgentChecks(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.repo = Path(temp.name) / 'agents/sample'
        self.env = dict(os.environ, OFFSCRIPT_AGENT_ROOT=temp.name)
        (self.repo / 'scripts').mkdir(parents=True)
        self.tool = self.repo / 'scripts/agents.py'
        shutil.copyfile(Path(__file__).with_name('agents.py'), self.tool)
        self.git('init', '-q', '-b', 'main')
        self.git('add', '.')
        self.git('commit', '-qm', 'Initial version')
        self.git('branch', 'earlier')
        (self.repo / 'scripts/perf-gate.py').write_text('# integrator change\n')
        self.git('add', '.')
        self.git('commit', '-qm', 'Update gate')
        self.git('switch', '-qc', 'agent/sample')

    def git(self, *args):
        subprocess.run(['git', '-c', 'user.name=Test', '-c', 'user.email=test@example.org',
                        '-c', 'commit.gpgsign=false', *args], cwd=self.repo, check=True)

    def agents(self, *args, status=0):
        result = subprocess.run([sys.executable, self.tool, *args], cwd=self.repo,
                                env=self.env, text=True, capture_output=True)
        self.assertEqual(result.returncode, status, result.stderr)
        return result.stdout + result.stderr

    def test_main_and_explicit_base(self):
        self.git('commit', '--allow-empty', '-qm', 'Topic work')
        self.agents('check', '--path', '.')
        self.assertTrue(self.agents('list').strip().endswith('+1'))
        self.assertIn('scripts/perf-gate.py',
                      self.agents('check', 'sample', '--base', 'earlier', status=1))

    def test_protected_edit(self):
        with self.tool.open('a') as source:
            source.write('\n# topic edit\n')
        for state, command in [('unstaged', ()), ('staged', ('add', '.')),
                               ('committed', ('commit', '-qm', 'Edit agent script'))]:
            with self.subTest(state=state):
                if command:
                    self.git(*command)
                self.assertIn('scripts/agents.py', self.agents('check', '--path', '.', status=1))


if __name__ == '__main__':
    unittest.main()
