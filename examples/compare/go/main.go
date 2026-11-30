// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"math"
	"net/http"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"sync"
)

type triageAnswer struct {
	Category string
	Urgent   bool
	Reply    string
}

type rawTriageAnswer struct {
	Category *string `json:"category"`
	Urgent   *bool   `json:"urgent"`
	Reply    *string `json:"reply"`
}

type embeddingItem struct {
	Index     int       `json:"index"`
	Embedding []float32 `json:"embedding"`
}

type embeddingResponse struct {
	Data []embeddingItem `json:"data"`
}

type chatResponse struct {
	Choices []struct {
		Message struct {
			Content string `json:"content"`
		} `json:"message"`
	} `json:"choices"`
}

var docs = []string{
	"API rate limit is 600 requests per minute; HTTP 429 retries use exponential backoff.",
	"Refunds are approved within 14 days of purchase via billing portal ticket.",
	"Production database backups run daily at 02:00 UTC with 30-day point-in-time recovery.",
	"Mora compiler checks tensor dimensions at compile time with error codes E0301 to E0305.",
}

var queries = []string{
	"Our client hit HTTP 429 on burst traffic, what is the rate limit?",
	"Customer asked for a refund 10 days after buying.",
	"How does Mora catch matrix multiplication dimension errors?",
}

func loadDotenvFallback() {
	var candidates []string
	if exe, err := os.Executable(); err == nil {
		candidates = append(candidates, filepath.Join(filepath.Dir(exe), ".env"))
	}
	candidates = append(candidates, filepath.Join("examples", ".env"), ".env")

	for _, p := range candidates {
		raw, err := os.ReadFile(p)
		if err != nil {
			continue
		}
		for _, line := range strings.Split(string(raw), "\n") {
			s := strings.TrimSpace(line)
			if s == "" || strings.HasPrefix(s, "#") {
				continue
			}
			if rest, ok := strings.CutPrefix(s, "export "); ok {
				s = strings.TrimSpace(rest)
			}
			k, v, ok := strings.Cut(s, "=")
			if !ok {
				continue
			}
			key := strings.TrimSpace(k)
			val := strings.TrimSpace(v)
			if len(val) >= 2 && ((strings.HasPrefix(val, "\"") && strings.HasSuffix(val, "\"")) ||
				(strings.HasPrefix(val, "'") && strings.HasSuffix(val, "'"))) {
				val = val[1 : len(val)-1]
			} else if idx := strings.Index(val, " #"); idx >= 0 {
				val = strings.TrimSpace(val[:idx])
			}
			if key != "" && val != "" && os.Getenv(key) == "" {
				_ = os.Setenv(key, val)
			}
		}
	}
}

func stripJSONFence(raw string) string {
	trimmed := strings.TrimSpace(raw)
	if !strings.HasPrefix(trimmed, "```") {
		return trimmed
	}
	lines := strings.Split(trimmed, "\n")
	if len(lines) > 0 && strings.HasPrefix(lines[0], "```") {
		lines = lines[1:]
	}
	if len(lines) > 0 && strings.TrimSpace(lines[len(lines)-1]) == "```" {
		lines = lines[:len(lines)-1]
	}
	return strings.TrimSpace(strings.Join(lines, "\n"))
}

func topDoc(docList []string, vecs [][]float32, q []float32) (string, error) {
	if len(vecs) == 0 || len(vecs) != len(docList) {
		return "", fmt.Errorf("embedding document count mismatch")
	}
	bestIdx := 0
	bestScore := float32(math.Inf(-1))
	for i, row := range vecs {
		if len(row) != len(q) {
			return "", fmt.Errorf("embedding dimension mismatch: %d vs %d", len(row), len(q))
		}
		var dot float32
		for j := range row {
			dot += row[j] * q[j]
		}
		if dot > bestScore {
			bestScore = dot
			bestIdx = i
		}
	}
	return docList[bestIdx], nil
}

func embedTexts(client *http.Client, baseURL, apiKey, model string, inputs []string) ([][]float32, error) {
	payload := map[string]any{"model": model, "input": inputs}
	bodyBytes, err := json.Marshal(payload)
	if err != nil {
		return nil, err
	}
	req, err := http.NewRequest("POST", baseURL+"/embeddings", bytes.NewReader(bodyBytes))
	if err != nil {
		return nil, err
	}
	req.Header.Set("Authorization", "Bearer "+apiKey)
	req.Header.Set("Content-Type", "application/json")

	resp, err := client.Do(req)
	if err != nil {
		return nil, fmt.Errorf("http embeddings error: %w", err)
	}
	defer resp.Body.Close()
	respBytes, err := io.ReadAll(resp.Body)
	if err != nil {
		return nil, err
	}
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		return nil, fmt.Errorf("embeddings status %d: %s", resp.StatusCode, string(respBytes))
	}

	var parsed embeddingResponse
	if err := json.Unmarshal(respBytes, &parsed); err != nil {
		return nil, fmt.Errorf("bad embedding json: %w", err)
	}
	sort.Slice(parsed.Data, func(i, j int) bool {
		return parsed.Data[i].Index < parsed.Data[j].Index
	})
	out := make([][]float32, len(parsed.Data))
	for i, item := range parsed.Data {
		out[i] = item.Embedding
	}
	return out, nil
}

func decodeStrictTriageAnswer(raw string) (triageAnswer, error) {
	dec := json.NewDecoder(strings.NewReader(raw))
	dec.DisallowUnknownFields()
	var parsed rawTriageAnswer
	if err := dec.Decode(&parsed); err != nil {
		return triageAnswer{}, err
	}
	if tok, err := dec.Token(); err != io.EOF {
		return triageAnswer{}, fmt.Errorf("unexpected trailing token %v", tok)
	}
	if parsed.Category == nil || parsed.Urgent == nil || parsed.Reply == nil {
		return triageAnswer{}, fmt.Errorf("missing required field in TriageAnswer")
	}
	return triageAnswer{
		Category: *parsed.Category,
		Urgent:   *parsed.Urgent,
		Reply:    *parsed.Reply,
	}, nil
}

func answerQuery(client *http.Client, baseURL, apiKey, model string, maxRetries int, ctx, question string) (triageAnswer, error) {
	schema := map[string]any{
		"type": "object",
		"properties": map[string]any{
			"category": map[string]any{"type": "string"},
			"urgent":   map[string]any{"type": "boolean"},
			"reply":    map[string]any{"type": "string"},
		},
		"required":             []string{"category", "urgent", "reply"},
		"additionalProperties": false,
	}
	prompt := fmt.Sprintf("Context: %s\nQuestion: %s\nReply in strict JSON with category, urgent (bool), and one concise sentence reply.", ctx, question)
	messages := []map[string]string{{"role": "user", "content": prompt}}
	var lastErr string

	for attempt := 0; attempt <= maxRetries; attempt++ {
		payload := map[string]any{
			"model":    model,
			"messages": messages,
			"response_format": map[string]any{
				"type": "json_schema",
				"json_schema": map[string]any{
					"name":   "TriageAnswer",
					"strict": true,
					"schema": schema,
				},
			},
		}
		bodyBytes, err := json.Marshal(payload)
		if err != nil {
			return triageAnswer{}, err
		}
		req, err := http.NewRequest("POST", baseURL+"/chat/completions", bytes.NewReader(bodyBytes))
		if err != nil {
			return triageAnswer{}, err
		}
		req.Header.Set("Authorization", "Bearer "+apiKey)
		req.Header.Set("Content-Type", "application/json")

		resp, err := client.Do(req)
		if err != nil {
			return triageAnswer{}, fmt.Errorf("http chat error: %w", err)
		}
		respBytes, err := io.ReadAll(resp.Body)
		resp.Body.Close()
		if err != nil {
			return triageAnswer{}, err
		}
		if resp.StatusCode < 200 || resp.StatusCode >= 300 {
			return triageAnswer{}, fmt.Errorf("chat status %d: %s", resp.StatusCode, string(respBytes))
		}

		var cr chatResponse
		if err := json.Unmarshal(respBytes, &cr); err != nil {
			return triageAnswer{}, err
		}
		if len(cr.Choices) == 0 {
			return triageAnswer{}, fmt.Errorf("missing choices in chat response")
		}
		content := cr.Choices[0].Message.Content
		cleaned := stripJSONFence(content)
		ans, err := decodeStrictTriageAnswer(cleaned)
		if err == nil {
			return ans, nil
		}
		lastErr = err.Error()
		messages = append(messages,
			map[string]string{"role": "assistant", "content": content},
			map[string]string{"role": "user", "content": fmt.Sprintf("Output did not match schema TriageAnswer (%s). Reply with valid JSON only.", err)},
		)
	}
	return triageAnswer{}, fmt.Errorf("LLM schema validation failed after retries: %s", lastErr)
}

func envOrDefault(key, def string) string {
	if v := strings.TrimSpace(os.Getenv(key)); v != "" {
		return v
	}
	return def
}

func main() {
	loadDotenvFallback()
	apiKey := os.Getenv("MORA_LLM_API_KEY")
	if apiKey == "" {
		fmt.Fprintln(os.Stderr, "error: MORA_LLM_API_KEY is not set")
		os.Exit(1)
	}
	baseURL := strings.TrimRight(envOrDefault("MORA_LLM_BASE_URL", "https://api.openai.com/v1"), "/")
	model := envOrDefault("MORA_LLM_MODEL", "gpt-4o-mini")
	embedModel := envOrDefault("MORA_EMBED_MODEL", "text-embedding-3-small")
	maxRetries := 2
	if raw := os.Getenv("MORA_LLM_MAX_RETRIES"); raw != "" {
		if v, err := strconv.Atoi(raw); err == nil && v >= 0 {
			if v > 5 {
				v = 5
			}
			maxRetries = v
		}
	}

	client := &http.Client{}
	vecs, err := embedTexts(client, baseURL, apiKey, embedModel, docs)
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: %v\n", err)
		os.Exit(1)
	}

	contexts := make([]string, len(queries))
	for i, qText := range queries {
		qv, err := embedTexts(client, baseURL, apiKey, embedModel, []string{qText})
		if err != nil {
			fmt.Fprintf(os.Stderr, "error: %v\n", err)
			os.Exit(1)
		}
		ctx, err := topDoc(docs, vecs, qv[0])
		if err != nil {
			fmt.Fprintf(os.Stderr, "error: %v\n", err)
			os.Exit(1)
		}
		contexts[i] = ctx
	}

	type result struct {
		ans triageAnswer
		err error
	}
	results := make([]result, len(queries))
	var wg sync.WaitGroup
	for i := range queries {
		wg.Add(1)
		go func(idx int) {
			defer wg.Done()
			ans, err := answerQuery(client, baseURL, apiKey, model, maxRetries, contexts[idx], queries[idx])
			results[idx] = result{ans: ans, err: err}
		}(i)
	}
	wg.Wait()

	for i, r := range results {
		if r.err != nil {
			fmt.Printf("[%d] error: %v\n", i, r.err)
		} else {
			fmt.Printf("[%d] %s | urgent=%v | %s\n", i, r.ans.Category, r.ans.Urgent, r.ans.Reply)
		}
	}
}
