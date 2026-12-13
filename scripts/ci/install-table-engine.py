"""Use the same Git revision as the production AppSDK consumer."""
from pathlib import Path
import subprocess
import tomllib

root = Path(__file__).resolve().parents[2]
dep = tomllib.loads((root / "rust/Cargo.toml").read_text())["dependencies"]["table_engine"]
lock = tomllib.loads((root / "rust/Cargo.lock").read_text())
expected = f"git+{dep['git']}?rev={dep['rev']}#{dep['rev']}"
sources = [pkg.get("source") for pkg in lock["package"] if pkg["name"] == "appsdk-table-engine"]
if dep["package"] != "appsdk-table-engine" or sources != [expected]:
    raise SystemExit("AppSDK Table Engine dependency and lock must agree")
subprocess.run(["cargo", "install", "--locked", "--git", dep["git"], "--rev",
                dep["rev"], dep["package"]], check=True)
