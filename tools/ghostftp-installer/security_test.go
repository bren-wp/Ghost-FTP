package main

import (
	"net/http"
	"net/http/httptest"
	"testing"
)

func TestInstallerLocalHandlerGuardsAllRoutes(t *testing.T) {
	const host = "127.0.0.1:12345"
	for _, path := range []string{"/", "/api/session", "/api/install", "/api/quit", "/api/window", "/api/browse-folder"} {
		for _, tc := range []struct {
			name, host, origin, site string
			want                     int
		}{
			{"local", host, "", "", http.StatusOK},
			{"same origin", host, "http://" + host, "same-origin", http.StatusOK},
			{"foreign host", "example.invalid:12345", "", "", http.StatusForbidden},
			{"foreign matching origin", "example.invalid:12345", "http://example.invalid:12345", "same-origin", http.StatusForbidden},
			{"wrong port", "127.0.0.1:12346", "", "", http.StatusForbidden},
			{"foreign origin", host, "http://example.invalid", "", http.StatusForbidden},
			{"null origin", host, "null", "", http.StatusForbidden},
			{"cross site", host, "", "cross-site", http.StatusForbidden},
		} {
			t.Run(path+"/"+tc.name, func(t *testing.T) {
				calls := 0
				handler := installerLocalHandler(host, http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
					calls++
					w.WriteHeader(http.StatusOK)
				}))
				req := httptest.NewRequest(http.MethodGet, "http://"+host+path, nil)
				req.Host = tc.host
				req.Header.Set("Origin", tc.origin)
				req.Header.Set("Sec-Fetch-Site", tc.site)
				rec := httptest.NewRecorder()
				handler.ServeHTTP(rec, req)
				if rec.Code != tc.want || (calls == 1) != (tc.want == http.StatusOK) {
					t.Fatalf("status=%d calls=%d, expected status=%d", rec.Code, calls, tc.want)
				}
				if rec.Header().Get("Cache-Control") != "no-store" {
					t.Fatal("missing security headers")
				}
			})
		}
	}
}
