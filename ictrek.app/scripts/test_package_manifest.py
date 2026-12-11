import copy
import io
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile
import unittest

import yaml


class PackageManifestValidationTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(__file__).resolve().parents[1]
        self.manifest = yaml.safe_load((self.root / 'src/manifest.yml').read_text())
        self.validator = re.search(
            r"<<'PYPROFILES'\n(.*?)\nPYPROFILES", (self.root / 'scripts/package.sh').read_text(), re.S
        ).group(1)

    def validate(self, manifest, omit_project=None):
        # Serialize exactly as the dependency resolver does. Both flow and
        # block YAML represent the same manifest contract.
        content = yaml.safe_dump(manifest, sort_keys=False).encode()
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory) / 'fixture.tar.gz'
            with tarfile.open(target, 'w:gz') as archive:
                member = tarfile.TarInfo('manifest.yml')
                member.size = len(content)
                archive.addfile(member, io.BytesIO(content))
                for project in manifest.get('projects', []):
                    if project['name'] != omit_project:
                        path = f"projects/{project['name']}/docker-compose.yml"
                        archive.add(self.root / 'src' / path, arcname=path)
            return subprocess.run(
                ['python3', '-', str(target), '/app/com.ictrek.v-scheduler'],
                input=self.validator, text=True, capture_output=True,
            )

    def test_profile_image_tags_accept_release_suffix_without_cross_profile_or_paths(self):
        script = (self.root / 'scripts/package.sh').read_text()
        check = next(line.strip() for line in script.splitlines() if 'invalid profile image tag' in line)
        for tag, valid in [('arm_20261105', True), ('arm_20261105_auto88', True), ('arm_20261105_fix-auto-ui', True), ('amd_20261105_auto88', False), ('arm_20261105_../bad', False), ('arm_20261105_', False)]:
            with self.subTest(tag=tag):
                result = subprocess.run(['bash', '-c', 'die() { exit 9; }; tag_prefix=arm; tag="$1"; ' + check, 'bash', tag], capture_output=True, text=True)
                self.assertEqual(result.returncode == 0, valid)

    def test_installed_images_start_offline_for_every_profile(self):
        compose = yaml.safe_load((self.root / 'src/docker-compose.yml').read_text())
        # All architecture/profile variants inherit their own service anchor.
        # Starting an installed app must not require registry connectivity.
        for name, service in compose['services'].items():
            with self.subTest(service=name):
                self.assertEqual(service.get('pull_policy'), 'missing')

    def test_only_service_image_variables_must_be_rendered_at_packaging(self):
        script = (self.root / 'scripts/package.sh').read_text()
        line = next(line.strip() for line in script.splitlines()
                    if "grep -Eq '^[[:space:]]*image:" in line)
        check = line + " exit 9; else exit 0; fi"
        for compose_text, expected in (
            ('    image: registry.example/app:v1\n'
             '    SCHEDULER_NODE_TEST_IMAGE: "${SCHEDULER_NODE_TEST_IMAGE:-registry.example/test:v1}"', 0),
            ('    image: "${V_SCHEDULER_ARM_IMAGE}"', 9),
            ('    image: ${V_SCHEDULER_ARM_IMAGE:-registry.example/app:v1}', 9),
        ):
            with self.subTest(compose_text=compose_text):
                result = subprocess.run(
                    ['bash', '-c', 'compose_text="$1"; ' + check, 'bash', compose_text],
                    capture_output=True,
                )
                self.assertEqual(result.returncode, expected, result.stderr)

    def test_resolved_manifest_format_is_accepted(self):
        result = self.validate(self.manifest)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_missing_cluster_project_template_is_rejected(self):
        result = self.validate(self.manifest, omit_project='etcd')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('Missing projects/etcd/docker-compose.yml', result.stderr)

    def test_invalid_category_or_missing_profile_is_rejected(self):
        for field, value in [('category', ['unsupported']), ('profiles', self.manifest['profiles'][:-1])]:
            manifest = copy.deepcopy(self.manifest)
            manifest[field] = value
            self.assertNotEqual(self.validate(manifest).returncode, 0)

    def test_disabled_or_misdirected_frontend_is_rejected(self):
        for field, value in [('enabled', False), ('basePath', '/wrong-app')]:
            manifest = copy.deepcopy(self.manifest)
            manifest['frontend'][field] = value
            self.assertNotEqual(self.validate(manifest).returncode, 0)



class ModelManagementPackagingTests(unittest.TestCase):
    def setUp(self):
        self.root=Path(__file__).resolve().parents[1]
        self.compose=yaml.safe_load((self.root/'src/docker-compose.yml').read_text())
        self.configs={item['name']:item for item in yaml.safe_load((self.root/'src/configs.yml').read_text())['configs']}

    def test_original_installation_contract_and_shared_hint_are_retained(self):
        required={'MODEL_HUB_SHARED_MODELS_PATH','MODEL_HUB_BACKEND_HOST_PORT','HF_MIRROR_ENABLED','HF_ENDPOINT','OLLAMA_PULL_MAX_ATTEMPTS','OLLAMA_PULL_RETRY_DELAY_SECONDS','OLLAMA_PULL_RETRY_MAX_DELAY_SECONDS','OLLAMA_PULL_SLOW_WINDOW_SECONDS','OLLAMA_PULL_MIN_SPEED_BYTES_PER_SECOND','OLLAMA_CONTEXT_LENGTH','OLLAMA_KEEP_ALIVE'}
        for role in ('QA','EMBEDDING','RERANK'):
            required.update({f'OLLAMA_{role}_MODEL',f'OLLAMA_{role}_PRELOAD_ENABLED',f'OLLAMA_{role}_NUM_PARALLEL'})
            self.assertIs(self.configs[f'OLLAMA_{role}_PRELOAD_ENABLED']['default'],False)
        required.update({'OLLAMA_EMBEDDING_CONTEXT_LENGTH','OLLAMA_RERANK_CONTEXT_LENGTH'})
        self.assertFalse(required-self.configs.keys())
        self.assertEqual(self.configs['MODEL_HUB_BACKEND_HOST_PORT']['default'],36005)
        self.assertIn('com.ictrek.model.storage',self.configs['MODEL_HUB_SHARED_MODELS_PATH']['hints'])

    def test_every_profile_shares_storage_and_preserves_the_three_ollama_roles(self):
        for profile in ('amd-cuda','amd-cpu','arm-cuda','arm-cpu','jetson-orin','jetson-thor','dgx-spark'):
            with self.subTest(profile=profile):
                selected=[s for s in self.compose['services'].values() if profile in s.get('profiles',[])]
                controller=next(s for s in selected if s.get('command',[None])[0]=='controller')
                node=next(s for s in selected if s.get('command',[None])[0]=='node-backend')
                ollama,=[s for s in selected if s['image'].startswith('${OLLAMA_SERVER_')]
                node_aliases=node['networks']['vos_default']['aliases']
                self.assertIn('v-scheduler-node-backend',node_aliases)
                self.assertIn('v-scheduler-model-hub',node_aliases)
                self.assertIn('v-scheduler-model-hub-backend',node_aliases)
                self.assertIn('${MODEL_HUB_BACKEND_HOST_PORT:-36005}:6005',node['ports'])
                self.assertNotIn('${MODEL_HUB_BACKEND_HOST_PORT:-36005}:6005',controller['ports'])
                self.assertEqual(controller['environment']['SCHEDULER_MODEL_HUB_COMPAT_LISTEN'],'0.0.0.0:6005')
                self.assertEqual(node['environment']['SCHEDULER_OLLAMA_ALIAS_PROXY'],'true')
                self.assertFalse(any(key.startswith(('VOS_POSTGRES_','SCHEDULER_PGV_')) for key in node['environment']))
                self.assertEqual(ollama['environment']['MODEL_HUB_REGISTER_URL'],'http://v-scheduler:6005')
                self.assertEqual(ollama['environment']['OLLAMA_PRELOAD_ENABLED'],'false')
                self.assertTrue(set(ollama['volumes']).issubset(node['volumes']))
                self.assertTrue(set(ollama['volumes']).issubset(controller['volumes']))
                for index,role in enumerate(('qa','embedding','rerank')):
                    self.assertIn(f'v-scheduler-ollama-{role}',node_aliases)
                    native=11434+index
                    compat=11535+index
                    self.assertIn(f'run {native} {compat} ',ollama['command'][0])
                    self.assertIn(f'${{OLLAMA_{role.upper()}_HOST_PORT:-{12434+index}}}:{native}',ollama['ports'])
                    self.assertIn(f'${{OLLAMA_{role.upper()}_GATEWAY_HOST_PORT:-{12535+index}}}:{compat}',ollama['ports'])
                self.assertEqual(len(set(ollama['ports'])),6)
                self.assertEqual(ollama.get('runtime')=='nvidia',profile not in ('amd-cpu','arm-cpu'))

    def test_packaging_resolves_original_ollama_column_and_direct_router_binding(self):
        script=(self.root/'scripts/package.sh').read_text()
        self.assertIn('"ollama_server" "swr.cn-southwest-2.myhuaweicloud.com/ictrek/ollama_server"',script)
        for sheet in ('AMD_with_cuda','ARM_with_cuda','ARM_without_cuda','l4t','thor_spark'):
            self.assertIn(sheet,script)
        for name,service in self.compose['services'].items():
            if name.startswith('controller-'):
                env=service['environment']
                self.assertEqual(env['V_ROUTER_MODEL_HUB_URL'],'')
                for role, native, gateway in (
                    ('QA', 11434, 11535),
                    ('EMBEDDING', 11435, 11536),
                    ('RERANK', 11436, 11537),
                ):
                    self.assertEqual(env[f'V_SCHEDULER_OLLAMA_{role}_URL'], f'http://v-scheduler-ollama:{gateway}')
                    self.assertEqual(env[f'OLLAMA_{role}_API_URL'], f'http://v-scheduler-ollama:{native}')
                    self.assertEqual(env[f'OLLAMA_{role}_GATEWAY_URL'], f'http://v-scheduler-ollama:{gateway}')

    def test_router_is_embedded_and_legacy_addresses_remain_compatible(self):
        self.assertFalse(any(name.startswith('gateway-') for name in self.compose['services']))
        for profile in ('amd-cuda','amd-cpu','arm-cuda','arm-cpu','jetson-orin','jetson-thor','dgx-spark'):
            selected=[s for s in self.compose['services'].values() if profile in s.get('profiles',[])]
            self.assertEqual(len(selected),3)
            controller=next(s for s in selected if s.get('command',[None])[0]=='controller')
            self.assertTrue({'v-router','v-router-backend','v-scheduler-gateway','v-scheduler'}.issubset(controller['networks']['vos_default']['aliases']))
            self.assertIn('${V_ROUTER_HOST_PORT:-22888}:8080',controller['ports'])
            self.assertIn('${SCHEDULER_HOST_PORT:-38120}:38120',controller['ports'])
            self.assertEqual(controller['environment']['V_ROUTER_ADDR'],':8080')
            self.assertEqual(controller['environment']['V_ROUTER_STATE_PATH'],'/gateway-data/state.json')
        self.assertNotIn('V_ROUTER_BACKEND|',(self.root/'scripts/package.sh').read_text())


    def test_local_inference_proxy_ports_are_published_for_every_profile(self):
        mapping = '${SCHEDULER_LOCAL_PROXY_PORT_RANGE:-31000-31100}'
        controllers = [
            service for service in self.compose['services'].values()
            if service.get('command', [None])[0] == 'controller'
        ]
        self.assertEqual(len(controllers), 6)
        for controller in controllers:
            self.assertIn(f'{mapping}:31000-31100/tcp', controller['ports'])
            self.assertEqual(controller['environment']['MODELINFER_LOCAL_PROXY_PUBLISHED_RANGE'], mapping)

    def test_original_ollama_rich_cells_and_platform_tag_prefixes(self):
        import json,os
        function=re.search(r"latest_image\(\) \{\n.*?\n\}\n\nload_feishu_auth",(self.root/'scripts/package.sh').read_text(),re.S).group(0).rsplit('\n\nload_feishu_auth',1)[0]
        repository='swr.cn-southwest-2.myhuaweicloud.com/ictrek/ollama_server'
        for profile,prefix,cell in [('amd','amd',repository),('arm-without-cuda','arm',[{'type':'url','text':repository}]),('thor-spark','thor',{'text':repository,'link':'http://unused.invalid'})]:
            env={**os.environ,'FIXTURE_JSON':json.dumps({'code':0,'data':{'valueRange':{'values':[[cell]]}}}),'FIXTURE_TAG':prefix+'_20261012','FIXTURE_PROFILE':profile,'FIXTURE_PREFIX':prefix,'FIXTURE_REPOSITORY':repository}
            script='set -euo pipefail\nprofile="$FIXTURE_PROFILE"\ndie(){ echo "$*" >&2; exit 1; }\nfind_component_column_letter(){ echo C; }\nfind_latest_tag(){ echo "$FIXTURE_TAG"; }\nget_range_values(){ echo "$FIXTURE_JSON"; }\n'+function+'\nlatest_image token sheet ollama_server "$FIXTURE_REPOSITORY" "$FIXTURE_PREFIX"\n'
            result=subprocess.run(['bash','-s'],input=script,text=True,capture_output=True,env=env,check=True)
            self.assertEqual(result.stdout.strip(),repository+':'+prefix+'_20261012')

if __name__ == '__main__':
    unittest.main()
