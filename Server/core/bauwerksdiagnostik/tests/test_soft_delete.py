"""Soft delete (DELETE and sync patch) and the permanent delete path for all diagnostic forms."""

import pytest
from rest_framework.test import APIClient

from core.assetverwaltung.models.bauwerksverwaltung_models import Bauwerk, Projekt
from core.bauwerksdiagnostik.models.projektspezifisch import Untersuchungsstelle
from core.bauwerksdiagnostik.views.untersuchungViews import _lookup_subclass

# (route of the own endpoint, model name for /Untersuchungsverfahren/?Untersuchung=)
FORMS = [
    ("Kernbohrung", "Kernbohrung"),
    ("RueckprallHammer", "Rueckprallhammer"),
    ("Rissbreitenmessung", "Rissbreitenmessung"),
    ("Chloridanalyse", "Chloridanalyse"),
    ("Druckfestigkeitspruefung", "Druckfestigkeitspruefung"),
]


@pytest.fixture
def client():
    return APIClient()


@pytest.fixture
def relations():
    projekt = Projekt.objects.create(projektnummer="P-1", name="Test")
    bauwerk = Bauwerk.objects.create(bezeichnung="BW-1")
    stelle = Untersuchungsstelle.objects.create(bauwerk=bauwerk, projekt=projekt, name="US-1")
    return {"projekt": projekt.pk, "bauwerk": bauwerk.pk, "untersuchungsstelle": stelle.pk,
            "datum": "2026-11-22"}


def create(client, route, relations):
    res = client.post(f"/api/bwd/{route}/", {**relations, "bemerkung": "x"}, format="json")
    assert res.status_code == 201, res.content
    return res.json()


def ids(res, key=None):
    assert res.status_code == 200, res.content
    data = res.json()
    rows = data[key] if key else data
    return [row["id"] for row in rows]


@pytest.mark.django_db
@pytest.mark.parametrize("route,name", FORMS)
def test_delete_is_soft_and_hides_the_record(client, relations, route, name):
    record = create(client, route, relations)
    assert client.delete(f"/api/bwd/{route}/{record['id']}/").status_code == 204

    row = _lookup_subclass(name).objects.get(pk=record["id"])
    assert row.is_deleted is True
    assert row.version == record["version"] + 1
    # hidden from both list endpoints and from retrieve …
    assert record["id"] not in ids(client.get(f"/api/bwd/{route}/"))
    assert record["id"] not in ids(client.get(f"/api/bwd/Untersuchungsverfahren/?Untersuchung={name}"), name)
    assert client.get(f"/api/bwd/{route}/{record['id']}/").status_code == 404
    # … but visible for the offline download
    assert record["id"] in ids(client.get(f"/api/bwd/{route}/?include_deleted=1"))
    assert record["id"] in ids(
        client.get(f"/api/bwd/Untersuchungsverfahren/?Untersuchung={name}&include_deleted=1"), name)


@pytest.mark.django_db
@pytest.mark.parametrize("route,name", FORMS)
def test_generic_delete_is_soft(client, relations, route, name):
    record = create(client, route, relations)
    res = client.delete(f"/api/bwd/Untersuchungsverfahren/{record['id']}/?Untersuchung={name}")
    assert res.status_code == 204
    assert _lookup_subclass(name).objects.get(pk=record["id"]).is_deleted is True


@pytest.mark.django_db
@pytest.mark.parametrize("route,name", FORMS)
def test_sync_patch_soft_deletes_and_is_repeatable(client, relations, route, name):
    record = create(client, route, relations)
    body = [{"id": record["id"], "patch": [{"field": "is_deleted", "base": False, "new": True}]}]

    res = client.patch(f"/api/bwd/{route}/sync/", body, format="json")
    assert res.status_code == 200, res.content
    assert res.json()["saved"][0]["is_deleted"] is True
    assert _lookup_subclass(name).objects.get(pk=record["id"]).is_deleted is True

    # Sent again (answer lost): the server already has the value → no conflict.
    again = client.patch(f"/api/bwd/{route}/sync/", body, format="json")
    assert again.status_code == 200, again.content
    assert again.json()["conflicts"] == []


@pytest.mark.django_db
@pytest.mark.parametrize("route,name", FORMS)
def test_permanent_delete_removes_the_row(client, relations, route, name):
    model = _lookup_subclass(name)
    first = create(client, route, relations)
    second = create(client, route, relations)

    # own endpoint, also for an already soft-deleted record
    client.delete(f"/api/bwd/{route}/{first['id']}/")
    assert client.delete(f"/api/bwd/{route}/{first['id']}/permanent/").status_code == 204
    assert not model.objects.filter(pk=first["id"]).exists()

    # generic endpoint
    res = client.delete(f"/api/bwd/Untersuchungsverfahren/{second['id']}/permanent/?Untersuchung={name}")
    assert res.status_code == 204
    assert not model.objects.filter(pk=second["id"]).exists()


@pytest.mark.django_db
def test_permanent_path_only_for_soft_delete_models(client):
    res = client.delete("/api/bwd/Material/1/permanent/")
    assert res.status_code == 405
