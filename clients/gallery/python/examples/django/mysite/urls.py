from django.urls import path

from screenshots import views

urlpatterns = [
    path("screenshots/", views.screenshots, name="screenshots"),
]
