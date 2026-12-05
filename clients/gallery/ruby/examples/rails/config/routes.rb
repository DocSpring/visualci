# frozen_string_literal: true

Rails.application.routes.draw do
  root 'home#index'
  get 'screenshots', to: 'screenshots#index'
end
