# frozen_string_literal: true

class ScreenshotsController < ApplicationController
  def index
    @manifest = Screenshots.manifest
  end
end
