"""decanter's emit.py, unchanged except that mfence stops loudly. usage: Y0_EXE=... Y0_OUT=... convert_decanter.py DECANTER_RECOMP"""
import importlib
import sys
from typing import Any

import loud_fences

if __name__ == "__main__":
    sys.path.insert(0, sys.argv[1])
    lift: Any = importlib.import_module("lift")
    loud_fences.install(lift)
    emit: Any = importlib.import_module("emit")
    emit.main()
