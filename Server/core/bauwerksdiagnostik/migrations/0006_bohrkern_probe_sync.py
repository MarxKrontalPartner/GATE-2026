from django.db import migrations, models


class Migration(migrations.Migration):
    dependencies = [("bauwerksdiagnostik", "0005_untersuchungsstelle_media_sync")]
    operations = [
        migrations.AddField(model_name="bohrkern", name="version", field=models.PositiveIntegerField(default=1)),
        migrations.AddField(model_name="probe", name="version", field=models.PositiveIntegerField(default=1)),
    ]
