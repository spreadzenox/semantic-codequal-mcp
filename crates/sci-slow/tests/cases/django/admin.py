from django.contrib import admin
from rest_framework import serializers, viewsets
from app.models import Check, Ping, Project


@admin.register(Project)
class ProjectAdmin(admin.ModelAdmin):
    list_display = ("name", "yes_checks")

    def yes_checks(self, obj):
        return obj.check_set.filter(up=True).count()

    def no_not_shown(self, obj):
        return obj.check_set.count()


@admin.register(Check)
class CheckAdmin(admin.ModelAdmin):
    list_display = ("id", "yes_project", "no_key", "no_loaded")

    def yes_project(self, obj):
        return obj.project.name

    def no_key(self, obj):
        return obj.project.id

    def no_loaded(self, obj):
        return obj.up_total


class CheckSerializer(serializers.ModelSerializer):
    yes_last = serializers.SerializerMethodField()

    class Meta:
        model = Check
        fields = ("yes_last",)

    def get_yes_last(self, obj):
        return obj.pings.order_by("-created").first().created


class CheckViewSet(viewsets.ModelViewSet):
    serializer_class = CheckSerializer


class AloneSerializer(serializers.ModelSerializer):
    total = serializers.SerializerMethodField()

    def get_total(self, obj):
        return obj.pings.filter(up=True).count()


class PingSerializer(serializers.ModelSerializer):
    owner = AloneSerializer()  # YES

    class Meta:
        model = Ping


class PingViewSet(viewsets.ModelViewSet):
    serializer_class = PingSerializer
