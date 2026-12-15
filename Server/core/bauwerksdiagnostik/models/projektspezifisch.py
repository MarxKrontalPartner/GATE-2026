"""Project-specific models.

The structure is Bauwerk -> Untersuchungsstelle -> Untersuchungsverfahren.
Untersuchungsstelle references the Bauwerk directly (field ``bauwerk``).
Naming uses the plain ``name`` field.
"""

from django.db import models, transaction

from core.assetverwaltung.models.assetverwaltung_models import BaseModel
from core.assetverwaltung.models.bauwerksverwaltung_models import Bauwerk, Projekt

from .algemein import Media
from .untersuchung import Untersuchungsverfahren, _all_concrete_subclasses


# ==================================================================================================
# Untersuchungsstelle
# ==================================================================================================
class Untersuchungsstelle(BaseModel):
    class Meta(BaseModel.Meta):
        ordering = []
        verbose_name = "Untersuchungsstelle"
        verbose_name_plural = "Untersuchungsstellen"

    bauwerk = models.ForeignKey(
        Bauwerk,
        on_delete=models.CASCADE,
        related_name="untersuchungsstellen",
    )
    projekt = models.ForeignKey(
        Projekt,
        on_delete=models.SET_NULL,
        related_name="untersuchungsstellen",
        null=True,
        blank=True,
    )
    name = models.CharField(max_length=100, blank=True)
    bemerkung = models.TextField(blank=True)
    lagenbezugHoehe = models.CharField(max_length=100, blank=True, null=True)
    hoehe = models.FloatField(blank=True, null=True)
    lagenbezugAbstand1 = models.CharField(max_length=100, blank=True, null=True)
    abstand1 = models.FloatField(blank=True, null=True)
    lagenbezugAbstand2 = models.CharField(max_length=100, blank=True, null=True)
    abstand2 = models.FloatField(blank=True, null=True)

    media = models.ManyToManyField(Media, blank=True)

    # Incremented on every successful submit of the sync endpoint
    version = models.PositiveIntegerField(default=1)
    # Soft delete, like the Untersuchungsverfahren (see untersuchung.py)
    is_deleted = models.BooleanField(default=False, db_index=True)

    # Fields that may be changed via the sync endpoint (no M2M fields)
    EDITABLE = [
        "name",
        "bemerkung",
        "lagenbezugHoehe",
        "hoehe",
        "lagenbezugAbstand1",
        "abstand1",
        "lagenbezugAbstand2",
        "abstand2",
        "projekt",
        "bauwerk",
        "is_deleted",
    ]

    def save(self, *args, **kwargs):
        with transaction.atomic():
            super().save(*args, **kwargs)
            if self.is_deleted:
                self._soft_delete_untersuchungen()

    def _soft_delete_untersuchungen(self):
        """A deleted Untersuchungsstelle takes its Untersuchungen along."""
        for model in _all_concrete_subclasses(Untersuchungsverfahren):
            model.objects.filter(untersuchungsstelle=self, is_deleted=False).update(
                is_deleted=True, version=models.F("version") + 1
            )

    def __str__(self):
        return self.name or f"Untersuchungsstelle {self.pk}"
