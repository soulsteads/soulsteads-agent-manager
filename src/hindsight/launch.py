"""Launch the reviewed Hindsight console script with only managed settings."""
import asyncio
import json
import os
from pathlib import Path
import sys

import asyncpg


ALLOWED = frozenset('''
HINDSIGHT_API_DATABASE_URL
HINDSIGHT_API_TENANT_EXTENSION
HINDSIGHT_API_TENANT_API_KEY
HINDSIGHT_API_LLM_PROVIDER
HINDSIGHT_API_LLM_MODEL
HINDSIGHT_API_LLM_BASE_URL
HINDSIGHT_API_LLM_API_KEY
HINDSIGHT_API_EMBEDDINGS_PROVIDER
HINDSIGHT_API_EMBEDDINGS_TEI_URL
HINDSIGHT_API_EMBEDDINGS_OPENAI_BASE_URL
HINDSIGHT_API_EMBEDDINGS_OPENAI_MODEL
HINDSIGHT_API_EMBEDDINGS_OPENAI_API_KEY
HINDSIGHT_API_RERANKER_PROVIDER
HINDSIGHT_API_KB_EMBEDDINGS_PROVIDER
HINDSIGHT_API_WORKER_ID
HINDSIGHT_API_MCP_ENABLED
'''.split())

root = Path(__file__).parent
try:
    with (root / 'settings.json').open('rb') as file:
        raw = file.read(131073)
    if len(raw) > 131072:
        raise ValueError
    settings = json.loads(raw)
    if (not isinstance(settings, dict) or set(settings) - ALLOWED
            or not all(isinstance(v, str) for v in settings.values())
            or not settings.get('HINDSIGHT_API_DATABASE_URL', '').startswith(('postgresql://', 'postgres://'))
            or settings.get('HINDSIGHT_API_TENANT_EXTENSION') != 'hindsight_api.extensions.builtin.tenant:ApiKeyTenantExtension'
            or len(settings.get('HINDSIGHT_API_TENANT_API_KEY', '')) < 16):
        raise ValueError
    if len(sys.argv) != 2 or not 1024 <= int(sys.argv[1]) <= 65535:
        raise ValueError
except (OSError, ValueError, TypeError):
    raise SystemExit('invalid managed Hindsight settings') from None

environment = {
    'HOME': str(root / 'home'),
    'PATH': '/usr/bin:/bin',
    'LANG': 'C.UTF-8',
    'PYTHON_DOTENV_DISABLED': '1',
    'HINDSIGHT_API_RUN_MIGRATIONS_ON_STARTUP': 'false',
    **settings,
}


async def verify_database():
    # This exact head comes from the pinned 1.4.1 wheel's Alembic graph. The
    # managed API must not upgrade a previous or unknown revision at startup.
    conn = await asyncpg.connect(settings['HINDSIGHT_API_DATABASE_URL'], timeout=5, command_timeout=5)
    try:
        async with conn.transaction(isolation='repeatable_read', readonly=True):
            eligible = await conn.fetchval('''
                SELECT current_schema = 'public'
                    AND pg_get_userbyid(datdba) = current_user
                    AND NOT datistemplate
                    AND EXISTS (SELECT 1 FROM pg_catalog.pg_extension WHERE extname = 'vector')
                FROM pg_catalog.pg_database WHERE datname = current_database()
            ''')
            if not eligible:
                raise SystemExit('Hindsight requires the owner of a dedicated PostgreSQL database with public schema and pgvector')
            admitted = False
            if await conn.fetchval("SELECT to_regclass('public.alembic_version') IS NOT NULL"):
                records = await conn.fetch('SELECT version_num FROM public.alembic_version LIMIT 2')
                admitted = [record['version_num'] for record in records] == ['987888d4c7fa']
            if not admitted:
                raise SystemExit('Hindsight database revision does not match the pinned API; prepare it separately, no migration was run')
    finally:
        await conn.close(timeout=5)


# asyncpg uses HOME to locate the private CA. Do not pass unreviewed
# inherited variables either to the preflight connection or to the API.
os.environ.clear()
os.environ.update(environment)
try:
    asyncio.run(verify_database())
except Exception:
    raise SystemExit('Hindsight PostgreSQL admission failed; check the private connection and CA settings') from None

os.execve(sys.executable, [sys.executable, '-I', str(root / 'runtime/bin/hindsight-api'),
                           '--host', '127.0.0.1', '--port', sys.argv[1], '--no-access-log'], environment)
