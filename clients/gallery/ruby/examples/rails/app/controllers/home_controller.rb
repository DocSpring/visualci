# frozen_string_literal: true

class HomeController < ApplicationController
  def index
    @manifest = Screenshots.manifest
  end
end
