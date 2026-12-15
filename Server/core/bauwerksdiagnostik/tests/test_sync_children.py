import pytest
from rest_framework.test import APIClient
from core.assetverwaltung.models.bauwerksverwaltung_models import Bauwerk, Projekt, Person
from core.bauwerksdiagnostik.models.algemein import Material
from core.bauwerksdiagnostik.models.projektspezifisch import Untersuchungsstelle

@pytest.mark.django_db
def test_create_and_sync_dependencies():
    client = APIClient()
    building = Bauwerk.objects.create(bezeichnung="Test")
    project = Projekt.objects.create(projektnummer="T", name="Test")
    stelle = Untersuchungsstelle.objects.create(name="Test", bauwerk=building, projekt=project)
    def create(route, payload):
        response = client.post(f"/api/bwd/{route}/", [payload], format="json")
        assert response.status_code == 201, response.content
        return response.json()[0]
    material = Material.objects.create(name="Beton")
    person = Person.objects.create(name="Test", vorname="Test", stellenbezeichnung="IT")
    core = create("Bohrkern", {"name": "Core", "material": [material.pk]})
    assert core["material"] == [material.pk]
    sample = create("Probe", {"probenbezeichnung": "P", "bohrkern": core["id"], "bauwerk_id": building.pk, "projekt_id": project.pk})
    base = {"datum": "2026-12-15", "bauwerk": building.pk, "projekt": project.pk, "untersuchungsstelle": stelle.pk}
    drill = create("Kernbohrung", {**base, "bohrkern": core["id"], "bearbeiter": [person.pk]})
    assert drill["bearbeiter"] == [person.pk]
    chloride = create("Chloridanalyse", {**base, "probe": sample["id"]})
    assert drill["bohrkern"] == core["id"]
    assert chloride["probe"] == sample["id"]
    response = client.patch("/api/bwd/Bohrkern/sync/", [{"id": core["id"], "patch": [{"field": "name", "base": "Core", "new": "Edited"}]}], format="json")
    assert response.status_code == 200, response.content
    assert response.json()["saved"][0]["version"] == 2

    relation = [{"id": drill["id"], "patch": [{"field": "bearbeiter", "base": [person.pk], "new": []}]}]
    response = client.patch("/api/bwd/Kernbohrung/sync/", relation, format="json")
    assert response.status_code == 200, response.content
    assert response.json()["saved"][0]["bearbeiter"] == []
    retry = client.patch("/api/bwd/Kernbohrung/sync/", relation, format="json")
    assert retry.status_code == 200, retry.content
    assert retry.json()["conflicts"] == []
