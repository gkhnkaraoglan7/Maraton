"""Faz 0 envanter ölçümü belge ile canlı değerleri eşler."""

from __future__ import annotations

import importlib.util
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
INVENTORY = ROOT / "docs" / "INVENTORY.md"
SCRIPT = ROOT / "scripts" / "measure_inventory.py"


def _inventory_module():
    spec = importlib.util.spec_from_file_location("measure_inventory", SCRIPT)
    if spec is None or spec.loader is None:
        raise RuntimeError("scripts/measure_inventory.py yüklenemedi")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class InventoryMeasurementTests(unittest.TestCase):
    def test_two_measurements_are_stable(self) -> None:
        inventory = _inventory_module()
        first = inventory.measure_inventory()
        second = inventory.measure_inventory()
        for field in inventory.required_inventory_fields():
            self.assertEqual(first[field], second[field], field)

    def test_inventory_document_matches_live_measurement(self) -> None:
        inventory = _inventory_module()
        measured = inventory.measure_inventory()
        text = INVENTORY.read_text(encoding="utf-8")
        for field in inventory.required_inventory_fields():
            value = str(measured[field])
            self.assertIn(
                value,
                text,
                f"{field}={value} docs/INVENTORY.md içinde yok",
            )


if __name__ == "__main__":
    unittest.main()
