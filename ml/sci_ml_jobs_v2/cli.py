"""python -m sci_ml_jobs_v2.cli train-all --dry-run | campaign <stage> | oss-validate | embed-oss"""

import argparse
import json
import sys
from importlib import import_module

from .modal_v2 import STAGES, campaign, plan


def main(argv=None):
    argv = sys.argv[1:] if argv is None else list(argv)
    if argv[:1] == ["campaign"]:
        from .campaign_v2 import main as campaign_main

        return campaign_main(argv[1:])
    if argv[:1] == ["oss-validate"]:
        from .oss_validate_v2 import main as oss_main

        return oss_main(argv[1:])
    if argv[:1] == ["embed-oss"]:
        from .embed_oss import main as embed_oss_main

        return embed_oss_main(argv[1:])
    parser = argparse.ArgumentParser()
    parser.add_argument("stage", choices=("train-all", *STAGES))
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--data", default="../data")
    parser.add_argument(
        "--recipe", help="Pinned experiment module with prepared model/data adapters"
    )
    parser.add_argument("--budget-db")
    args = parser.parse_args(argv)
    if args.dry_run:
        result = plan(args.stage)
    else:
        if not args.recipe or not args.budget_db:
            parser.error("Live work requires --recipe and --budget-db")
        until = STAGES[-1] if args.stage == "train-all" else args.stage
        result = campaign(args.data, args.budget_db, import_module(args.recipe), until=until)
    print(json.dumps(result, allow_nan=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
