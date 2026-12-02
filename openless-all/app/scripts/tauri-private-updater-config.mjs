#!/usr/bin/env node
import { readFileSync } from 'node:fs';
import process from 'node:process';

const rawEndpoints = process.env.OPENLESS_UPDATE_ENDPOINTS || '';
const lanBaseUrl = process.env.OPENLESS_UPDATE_LAN_BASE_URL || '';
const publicBaseUrl = process.env.OPENLESS_UPDATE_PUBLIC_BASE_URL || '';
const createUpdaterArtifacts = process.env.OPENLESS_CREATE_UPDATER_ARTIFACTS === '1';

function splitList(value) {
  return value
    .split(/[\n,]/)
    .map(part => part.trim())
    .filter(Boolean);
}

function normalizeBaseUrl(value, name) {
  if (!value) return '';
  validateHttpUrl(value, name);
  return value.replace(/\/+$/, '');
}

function validateHttpUrl(value, name) {
  let url;
  try {
    url = new URL(value);
  } catch {
    throw new Error(`${name} must be a valid http(s) URL: ${value}`);
  }
  if (url.protocol !== 'http:' && url.protocol !== 'https:') {
    throw new Error(`${name} must use http or https: ${value}`);
  }
}

function validateHttpsUrl(value, name) {
  let url;
  try {
    url = new URL(value);
  } catch {
    throw new Error(`${name} must be a valid https URL: ${value}`);
  }
  if (url.protocol !== 'https:') {
    throw new Error(`${name} must use https because Tauri updater rejects insecure endpoints: ${value}`);
  }
}

function manifestEndpoint(baseUrl, lane) {
  return `${baseUrl}/latest-{{target}}-{{arch}}-${lane}.json`;
}

function buildEndpoints() {
  const explicit = splitList(rawEndpoints);
  if (explicit.length > 0) {
    explicit.forEach((endpoint, index) => validateHttpsUrl(endpoint, `OPENLESS_UPDATE_ENDPOINTS[${index}]`));
    return explicit;
  }

  const endpoints = [];
  const lan = normalizeBaseUrl(lanBaseUrl, 'OPENLESS_UPDATE_LAN_BASE_URL');
  const pub = normalizeBaseUrl(publicBaseUrl, 'OPENLESS_UPDATE_PUBLIC_BASE_URL');
  if (lan) {
    const endpoint = manifestEndpoint(lan, 'lan');
    validateHttpsUrl(endpoint, 'OPENLESS_UPDATE_LAN_BASE_URL');
    endpoints.push(endpoint);
  }
  if (pub) {
    const pubOrigin = new URL(pub).origin;
    const unified = process.env.OPENLESS_UPDATE_UNIFIED_MANIFEST_URL || `${pubOrigin}/updater/latest.json`;
    validateHttpsUrl(unified, 'OPENLESS_UPDATE_UNIFIED_MANIFEST_URL');
    endpoints.push(unified);

    const endpoint = manifestEndpoint(pub, 'public');
    validateHttpsUrl(endpoint, 'OPENLESS_UPDATE_PUBLIC_BASE_URL');
    endpoints.push(endpoint);
  }
  return endpoints;
}

const config = {};
if (createUpdaterArtifacts) {
  config.bundle = { createUpdaterArtifacts: true };
}

const endpoints = buildEndpoints();
if (endpoints.length > 0) {
  const tauriConfig = JSON.parse(readFileSync(new URL('../src-tauri/tauri.conf.json', import.meta.url), 'utf8'));
  config.plugins = {
    updater: {
      ...tauriConfig.plugins?.updater,
      endpoints,
    },
  };
}

process.stdout.write(`${JSON.stringify(config)}\n`);
