-- A device's licenses (NOT-537): a refresh claims the tokens activated on its device key since.
CREATE INDEX activations_device ON activations (device);
