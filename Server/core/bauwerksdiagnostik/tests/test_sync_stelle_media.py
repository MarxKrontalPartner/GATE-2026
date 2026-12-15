"""Offline sync of Untersuchungsstelle and Media (same endpoints as the diagnostic forms)."""

import io
import uuid

import pytest
from django.core.files.uploadedfile import SimpleUploadedFile
from PIL import Image
from rest_framework.test import APIClient

from core.assetverwaltung.models.bauwerksverwaltung_models import Bauwerk, Projekt
from core.bauwerksdiagnostik.models.algemein import Media
from core.bauwerksdiagnostik.models.bohrung import Kernbohrung
from core.bauwerksdiagnostik.models.projektspezifisch import Untersuchungsstelle

FORMS = [
    "RueckprallHammer",
    "Kernbohrung",
    "Rissbreitenmessung",
    "Chloridanalyse",
    "Druckfestigkeitspruefung",
]


@pytest.fixture(autouse=True)
def media_root(settings, tmp_path):
    settings.MEDIA_ROOT = tmp_path
    return tmp_path


@pytest.fixture
def client():
    return APIClient()


@pytest.fixture
def stelle():
    projekt = Projekt.objects.create(projektnummer="P-1", name="Test")
    bauwerk = Bauwerk.objects.create(bezeichnung="BW-1")
    return Untersuchungsstelle.objects.create(
        bauwerk=bauwerk, projekt=projekt, name="US-1"
    )


def form(client, stelle, route="Kernbohrung"):
    res = client.post(
        f"/api/bwd/{route}/",
        {
            "projekt": stelle.projekt_id,
            "bauwerk": stelle.bauwerk_id,
            "untersuchungsstelle": stelle.pk,
            "datum": "2026-12-14",
            "bemerkung": "alt",
        },
        format="json",
    )
    assert res.status_code == 201, res.content
    return res.json()


def upload(client, model_name, model_pk, **extra):
    buffer = io.BytesIO()
    Image.new("RGB", (4, 3), "red").save(buffer, format="PNG")
    return client.post(
        "/api/bwd/Media/",
        {
            "name": "Foto",
            "datei": SimpleUploadedFile("f.png", buffer.getvalue(), "image/png"),
            "model_name": model_name,
            "model_pk": model_pk,
            "media_type": "image",
            **extra,
        },
        format="multipart",
    )


def sync(client, route, *items):
    body = [
        {"id": pk, "patch": [{"field": f, "base": b, "new": n} for f, b, n in patch]}
        for pk, patch in items
    ]
    return client.patch(f"/api/bwd/{route}/sync/", body, format="json")


# ---------------------------------------------------------------- Untersuchungsstelle


@pytest.mark.django_db
def test_stelle_bulk_create_keeps_order(client, stelle):
    base = {"bauwerk": stelle.bauwerk_id, "projekt": stelle.projekt_id, "bemerkung": ""}
    res = client.post(
        "/api/bwd/Untersuchungsstelle/",
        [{**base, "name": "erste", "hoehe": 1.5}, {**base, "name": "zweite"}],
        format="json",
    )
    assert res.status_code == 201, res.content
    assert [(r["name"], r["version"]) for r in res.json()] == [("erste", 1), ("zweite", 1)]


@pytest.mark.django_db
def test_stelle_sync_saves_several_and_reports_conflicts(client, stelle):
    other = Untersuchungsstelle.objects.create(bauwerk=stelle.bauwerk, name="US-2")
    third = Untersuchungsstelle.objects.create(bauwerk=stelle.bauwerk, name="Server")
    res = sync(
        client,
        "Untersuchungsstelle",
        (stelle.pk, [("name", "US-1", "neu"), ("hoehe", None, 2.5)]),
        (other.pk, [("bemerkung", "", "geprüft")]),
        (third.pk, [("name", "US-3", "App")]),
    )
    assert res.status_code == 409, res.content
    assert [r["version"] for r in res.json()["saved"]] == [2, 2]
    assert res.json()["conflicts"][0]["conflicts"] == [
        {"field": "name", "server_value": "Server"}
    ]
    stelle.refresh_from_db()
    other.refresh_from_db()
    assert (stelle.name, stelle.hoehe, other.bemerkung) == ("neu", 2.5, "geprüft")


@pytest.mark.django_db
@pytest.mark.parametrize("via_sync", [True, False])
def test_deleting_a_stelle_hides_it_and_its_untersuchungen(client, stelle, via_sync):
    record = form(client, stelle)
    if via_sync:
        res = sync(client, "Untersuchungsstelle", (stelle.pk, [("is_deleted", False, True)]))
        assert res.status_code == 200, res.content
    else:
        assert client.delete(f"/api/bwd/Untersuchungsstelle/{stelle.pk}/").status_code == 204

    row = Kernbohrung.objects.get(pk=record["id"])
    assert (row.is_deleted, row.version) == (True, 2)
    url = f"/api/bwd/Untersuchungsstelle/?bauwerk_id={stelle.bauwerk_id}"
    assert client.get(url).json() == []
    assert [r["id"] for r in client.get(f"{url}&include_deleted=1").json()] == [stelle.pk]
    by_bauwerk = f"/api/bwd/UntersuchungsstelleByBauwerk/?bauwerk_id={stelle.bauwerk_id}"
    assert client.get(by_bauwerk).json() == []


# ------------------------------------------------------------------------------ Media


@pytest.mark.django_db
def test_upload_links_media_to_its_record(client, stelle):
    record = form(client, stelle)
    res = upload(client, "kernbohrung", record["id"], link_field="bilder")
    assert res.status_code == 201, res.content
    bilder = Kernbohrung.objects.get(pk=record["id"]).bilder
    assert [m.pk for m in bilder.all()] == [res.json()["id"]]

    res = upload(client, "untersuchungsstelle", stelle.pk, link_field="media")
    assert res.status_code == 201, res.content
    assert [m.pk for m in stelle.media.all()] == [res.json()["id"]]


@pytest.mark.django_db
def test_repeated_upload_returns_the_same_record(client, stelle):
    record = form(client, stelle)
    key = str(uuid.uuid4())
    first = upload(client, "kernbohrung", record["id"], link_field="bilder", client_uuid=key)
    again = upload(client, "kernbohrung", record["id"], link_field="bilder", client_uuid=key)
    assert (first.status_code, again.status_code) == (201, 201), again.content
    assert first.json()["id"] == again.json()["id"]
    assert again.json()["media_type"] == "image"
    assert Media.objects.count() == 1


@pytest.mark.django_db
@pytest.mark.parametrize(
    "model_name,pk_offset,link_field",
    [("kernbohrung", 0, "bearbeiter"), ("unbekannt", 0, "bilder"), ("kernbohrung", 99, "bilder")],
)
def test_invalid_link_saves_nothing(client, stelle, model_name, pk_offset, link_field):
    record = form(client, stelle)
    res = upload(client, model_name, record["id"] + pk_offset, link_field=link_field)
    assert res.status_code == 400
    assert Media.objects.count() == 0


@pytest.mark.django_db
def test_media_sync_saves_details_and_rejects_the_file(client, stelle):
    media = [upload(client, "untersuchungsstelle", stelle.pk).json() for _ in range(2)]
    res = sync(
        client,
        "Media",
        *[(m["id"], [("name", "Foto", "Riss"), ("local_id", None, i)]) for i, m in enumerate(media)],
    )
    assert res.status_code == 200, res.content
    assert [(r["name"], r["local_id"], r["version"]) for r in res.json()["saved"]] == [
        ("Riss", 0, 2),
        ("Riss", 1, 2),
    ]
    assert client.get(f"/api/bwd/Media/{media[0]['id']}/content/").status_code == 200
    assert sync(client, "Media", (media[0]["id"], [("datei", "a", "b")])).status_code == 400


# ------------------------------------------------------------------------------ forms


@pytest.mark.django_db
@pytest.mark.parametrize("route", FORMS)
def test_several_records_of_a_form_sync_together(client, stelle, route):
    records = [form(client, stelle, route) for _ in range(2)]
    res = sync(client, route, *[(r["id"], [("bemerkung", "alt", "neu")]) for r in records])
    assert res.status_code == 200, res.content
    assert [(r["bemerkung"], r["version"]) for r in res.json()["saved"]] == [("neu", 2)] * 2


@pytest.mark.django_db
@pytest.mark.parametrize("route", FORMS)
def test_titelbild_syncs_and_a_deleted_photo_does_not_block(client, stelle, route):
    record = form(client, stelle, route)
    photo = upload(client, "untersuchungsstelle", stelle.pk).json()["id"]
    res = sync(client, route, (record["id"], [("titelBild", None, photo)]))
    assert res.status_code == 200, res.content
    assert res.json()["saved"][0]["titelBild"] == photo

    gone = sync(
        client, route,
        (record["id"], [("titelBild", photo, photo + 99), ("bemerkung", "alt", "neu")]),
    )
    assert gone.status_code == 200, gone.content
    saved = gone.json()["saved"][0]
    assert (saved["titelBild"], saved["bemerkung"]) == (photo, "neu")
