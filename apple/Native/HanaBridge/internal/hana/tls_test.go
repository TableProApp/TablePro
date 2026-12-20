package hana

import "testing"

func TestVerifyCAWithoutCACertificateIsRefused(t *testing.T) {
	for _, path := range []string{"", "   "} {
		config := connectionConfig{
			Host: "hana.corp.example", Port: 443, Username: "SYSTEM", TLSMode: tlsModeVerifyCA, CACertificatePath: path,
		}
		settings, failure := buildTLSConfig(config, config.hostName())
		if failure == nil || settings != nil {
			t.Fatalf("Verify CA with CA path %q was accepted", path)
		}
		if failure.Kind != kindConfiguration || failure.Message != "caCertificate" {
			t.Fatalf("Verify CA with CA path %q failed as %+v", path, failure)
		}
	}
}

func TestVerifyIdentityWithoutCACertificateChecksTheSystemRoots(t *testing.T) {
	config := connectionConfig{Host: "hana.corp.example", Port: 443, Username: "SYSTEM", TLSMode: tlsModeVerifyIdentity}
	settings, failure := buildTLSConfig(config, config.hostName())
	if failure != nil {
		t.Fatalf("Verify Identity without a CA certificate failed: %+v", failure)
	}
	if settings.InsecureSkipVerify || settings.RootCAs != nil || settings.ServerName != "hana.corp.example" {
		t.Fatalf("Verify Identity does not check the system roots and the host: %+v", settings)
	}
}
