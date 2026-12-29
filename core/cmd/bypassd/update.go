//go:build !android

package main

import (
	"encoding/json"
	"fmt"
	"net/http"
	"runtime"
	"strconv"
	"strings"
	"time"
)

const latestReleaseURL = "https://api.github.com/repos/Korsany/bypass-tunnel/releases/latest"

type UpdateInfo struct {
	Available bool   `json:"available"`
	Current   string `json:"current"`
	Latest    string `json:"latest"`
	URL       string `json:"url"`
	AssetName string `json:"asset_name,omitempty"`
	AssetURL  string `json:"asset_url,omitempty"`
	AssetSize int64  `json:"asset_size,omitempty"`
	// AssetSHA256 is the digest GitHub publishes for the asset.
	AssetSHA256 string `json:"asset_sha256,omitempty"`
	Notes       string `json:"notes,omitempty"`
}

func parseVersionParts(v string) []int {
	clean := strings.TrimPrefix(strings.TrimSpace(v), "v")
	if idx := strings.IndexAny(clean, "-+"); idx >= 0 {
		clean = clean[:idx]
	}
	raw := strings.Split(clean, ".")
	parts := make([]int, 0, len(raw))
	for _, p := range raw {
		n, err := strconv.Atoi(strings.TrimSpace(p))
		if err != nil {
			n = 0
		}
		parts = append(parts, n)
	}
	return parts
}

func compareVersions(a, b string) int {
	pa := parseVersionParts(a)
	pb := parseVersionParts(b)
	maxLen := len(pa)
	if len(pb) > maxLen {
		maxLen = len(pb)
	}
	for i := 0; i < maxLen; i++ {
		var va, vb int
		if i < len(pa) {
			va = pa[i]
		}
		if i < len(pb) {
			vb = pb[i]
		}
		if va != vb {
			if va > vb {
				return 1
			}
			return -1
		}
	}
	return 0
}

type ghAsset struct {
	Name               string `json:"name"`
	BrowserDownloadURL string `json:"browser_download_url"`
	Size               int64  `json:"size"`
	Digest             string `json:"digest"`
}

func pickDesktopAsset(assets []ghAsset) (name, url string, size int64) {
	for _, a := range assets {
		low := strings.ToLower(a.Name)
		switch runtime.GOOS {
		case "windows":
			if strings.Contains(low, "windows") && strings.HasSuffix(low, ".exe") &&
				!strings.Contains(low, "setup") && !strings.Contains(low, "installer") {
				return a.Name, a.BrowserDownloadURL, a.Size
			}
		case "linux":
			if strings.Contains(low, "linux") &&
				!strings.HasSuffix(low, ".tar.gz") &&
				!strings.HasSuffix(low, ".zip") &&
				!strings.HasSuffix(low, ".deb") &&
				!strings.HasSuffix(low, ".rpm") &&
				!strings.HasSuffix(low, ".sh") &&
				!strings.HasSuffix(low, ".appimage") &&
				!strings.HasSuffix(low, ".pkg.tar.zst") {
				return a.Name, a.BrowserDownloadURL, a.Size
			}
		}
	}
	return "", "", 0
}

func checkLatestRelease(currentVersion string) (UpdateInfo, error) {
	client := &http.Client{Timeout: 10 * time.Second}
	req, err := http.NewRequest(http.MethodGet, latestReleaseURL, nil)
	if err != nil {
		return UpdateInfo{}, err
	}
	req.Header.Set("User-Agent", "bypass-tunnel-desktop/"+currentVersion)
	req.Header.Set("Accept", "application/vnd.github+json")

	resp, err := client.Do(req)
	if err != nil {
		return UpdateInfo{}, fmt.Errorf("не удалось проверить обновления: %w", err)
	}
	defer resp.Body.Close()

	if resp.StatusCode != http.StatusOK {
		return UpdateInfo{}, fmt.Errorf("GitHub API вернул HTTP %d", resp.StatusCode)
	}

	var gh struct {
		TagName string    `json:"tag_name"`
		HTMLURL string    `json:"html_url"`
		Body    string    `json:"body"`
		Assets  []ghAsset `json:"assets"`
	}
	if err := json.NewDecoder(resp.Body).Decode(&gh); err != nil {
		return UpdateInfo{}, err
	}
	latest := strings.TrimPrefix(strings.TrimSpace(gh.TagName), "v")
	current := strings.TrimPrefix(strings.TrimSpace(currentVersion), "v")
	notes := strings.TrimSpace(gh.Body)
	if len(notes) > 600 {
		notes = notes[:600] + "…"
	}
	assetName, assetURL, assetSize := pickDesktopAsset(gh.Assets)
	return UpdateInfo{
		Available:   latest != "" && compareVersions(latest, current) > 0,
		Current:     current,
		Latest:      latest,
		URL:         gh.HTMLURL,
		AssetName:   assetName,
		AssetURL:    assetURL,
		AssetSize:   assetSize,
		AssetSHA256: assetDigest(gh.Assets, assetName),
		Notes:       notes,
	}, nil
}

func assetDigest(assets []ghAsset, name string) string {
	for _, a := range assets {
		if sum, ok := strings.CutPrefix(a.Digest, "sha256:"); ok && a.Name == name {
			return sum
		}
	}
	return ""
}
