from django.core.cache import cache
from django.db import models


class Project(models.Model):
    name = models.TextField()


class Check(models.Model):
    project = models.ForeignKey(Project, on_delete=models.CASCADE)

    def last_ping(self):
        return Ping.objects.filter(owner=self, kind=1).first()

    def cached_ping(self):
        return cache.get_or_set(self.pk, lambda: Ping.objects.filter(owner=self).first())

    @property
    def ping_total(self):
        return self.pings.count()

    @property
    def up_total(self):
        return self.pings.filter(up=True).count()


class Ping(models.Model):
    owner = models.ForeignKey(Check, related_name="pings", on_delete=models.CASCADE)


def project_by_name(name):
    return Project.objects.get(name=name)
